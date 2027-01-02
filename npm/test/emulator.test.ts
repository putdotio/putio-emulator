import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { after, before, test } from "node:test";
import { promisify } from "node:util";

import { account, PutilatorError, startPutilator } from "../src/index.ts";
import type {
  FaultEffect,
  OwnFamily,
  OwnFamilyInvite,
  OwnFamilyMember,
  OwnLastPayment,
  OwnPayment,
  OwnPaymentPlan,
  OwnPlan,
  OwnSubscription,
  Putilator,
  Situation,
  World,
} from "../src/index.ts";
import { findProgram } from "../src/program.ts";

const program = process.env.PUTILATOR ?? "";
let putilator: Putilator;

before(async () => {
  putilator = await startPutilator({ program });
});

after(() => putilator.stop());

const list = (world: World) =>
  fetch(`${world.url}/v2/files/list?parent_id=0`, {
    headers: { authorization: `Bearer ${world.token}` },
  });

test("every world has its own data", async () => {
  await using world = await putilator.openWorld({
    record: true,
    situation: {
      files: [{ id: 10, name: "Films", files: [{ id: 11, name: "Tide.mp4" }] }],
      feeds: [{ title: "Tides", url: "https://example.com/tides.xml", folder: 10 }],
    },
  });
  const reply = (await (await list(world)).json()) as { files: Array<{ name: string }> };
  assert.deepEqual(
    reply.files.map(({ name }) => name),
    ["Films"],
  );
  assert.deepEqual(
    (await world.log()).map(({ operation, status, unknown }) => [operation, status, unknown]),
    [["files.list", 200, false]],
  );
  const [record] = await world.records();
  assert.deepEqual(record?.query, { parent_id: "0" });
  assert.deepEqual(await putilator.log(), []);
});

test("a situation can give the account a plan, payments and a family", async () => {
  const subscription: OwnSubscription = { status: "ACTIVE", next_billing_date: "2027-02-01" };
  const plan: OwnPlan = { type: "subscription", subscription };
  const lastPayment: OwnLastPayment = { method: "card", provider: "Paddle" };
  const paymentPlan: OwnPaymentPlan = { name: "Shelf", price: "15.00", type: "subscription" };
  const payment: OwnPayment = { id: 1, amount: "15.00", date: "2027-01-02", plan: paymentPlan };
  const member: OwnFamilyMember = { id: 1, name: "robin", is_owner: true };
  const invite: OwnFamilyInvite = { code: "JOIN1" };
  const family: OwnFamily = { owner: "robin", members: [member], invites: [invite] };
  const situation: Situation = {
    account: {
      can_create_sub_account: true,
      expiration_date: "2027-02-01",
      last_payment: lastPayment,
      plan,
    },
    family,
    payments: [payment],
  };
  await using world = await putilator.openWorld({ situation });
  const get = (path: string) =>
    fetch(`${world.url}${path}`, { headers: { authorization: `Bearer ${world.token}` } }).then((reply) =>
      reply.json(),
    );
  const info = (await get("/v2/payment/info")) as {
    expiration_date: string;
    last_payment: { provider: string };
    plan: { code: string };
  };
  assert.equal(info.plan.code, "shelf-monthly");
  assert.equal(info.expiration_date, "2027-02-01T00:00:00");
  assert.equal(info.last_payment.provider, "Paddle");
  const history = (await get("/v2/payment/history")) as { payments: Array<{ amount: string }> };
  assert.equal(history.payments[0]?.amount, "15.00");
  const members = (await get("/v2/family/members")) as { members: Array<{ name: string }> };
  assert.deepEqual(
    members.members.map(({ name }) => name),
    ["robin"],
  );
  const invites = (await get("/v2/family/invites")) as { invites: Array<{ code: string }> };
  assert.deepEqual(
    invites.invites.map(({ code }) => code),
    ["JOIN1"],
  );

  const memberSituation: Situation = {
    account: { family_owner: "kim", is_sub_account: true },
    family: { owner: "kim", plan: "family" },
  };
  await using memberWorld = await putilator.openWorld({ situation: memberSituation });
  const memberInfo = (await fetch(`${memberWorld.url}/v2/account/info`, {
    headers: { authorization: `Bearer ${memberWorld.token}` },
  }).then((reply) => reply.json())) as { info: { family_owner: string; is_sub_account: boolean } };
  assert.equal(memberInfo.info.family_owner, "kim");
  assert.equal(memberInfo.info.is_sub_account, true);
});

test("a world can offer two HLS audio tracks", async () => {
  for (const situation of ["multi-audio", { multi_audio: true }] as const) {
    await using world = await putilator.openWorld({ situation });
    const reply = await fetch(`${world.url}/v2/files/1001/hls/media.m3u8?oauth_token=${world.token}`);
    assert.equal(reply.status, 200);
    assert.equal((await reply.text()).match(/#EXT-X-MEDIA:TYPE=AUDIO/g)?.length, 2);
  }
});

test("a fault ends after its times, and a reset ends all", async () => {
  await using world = await putilator.openWorld({ situation: "one-503" });
  assert.deepEqual(
    (await world.faults()).map(({ operation, times }) => [operation, times]),
    [["files.hls", 1]],
  );
  await world.fault("files.list", { status: 503 }, 1);
  assert.equal((await list(world)).status, 503);
  assert.equal((await list(world)).status, 200);
  assert.deepEqual(
    (await world.log()).map(({ fault }) => fault),
    [{ status: 503 }, null],
  );
  await world.fault("files.list", { status: 500 });
  await world.reset();
  assert.equal((await list(world)).status, 200);
  await world.fault("files.list", { status: 500 });
  await world.clearFaults();
  assert.equal((await list(world)).status, 200);
});

test("a player can distinguish an unreachable file from a service outage", async () => {
  await using world = await putilator.openWorld();
  const url = `${world.url}/v2/files/1001/hls/media.m3u8?oauth_token=${world.token}`;
  await world.fault("files.hls", { status: 503 });
  await world.fault("files.hls", "file_not_reachable", { file: 1001, times: 1 });
  assert.deepEqual(
    (await world.faults()).map(({ effect }) => effect),
    [{ status: 503 }, "file_not_reachable"],
  );
  for (const error of ["FILE_NOT_REACHABLE", "PUTILATOR_FAULT"]) {
    const reply = await fetch(url);
    assert.equal(reply.status, 503);
    assert.partialDeepStrictEqual(await reply.json(), { error_type: error });
  }
  assert.deepEqual((await world.log()).map(({ fault }) => fault), [
    "file_not_reachable",
    { status: 503 },
  ]);
});

test("a status fault exposes Retry-After to a web client", async () => {
  await using world = await putilator.openWorld();
  await world.fault("files.list", { status: 429 }, { retry_after_seconds: 0, times: 1 });
  assert.equal((await world.faults())[0]?.retry_after_seconds, 0);
  const reply = await fetch(`${world.url}/v2/files/list`, {
    headers: { authorization: `Bearer ${world.token}`, origin: "http://localhost:5173" },
  });
  assert.equal(reply.status, 429);
  assert.equal(reply.headers.get("retry-after"), "0");
  assert.match(reply.headers.get("access-control-expose-headers") ?? "", /\bretry-after\b/i);
});

test("a fault breaks one folder and leaves the others alone", async () => {
  await using world = await putilator.openWorld();
  await world.fault("files.list", { status: 503 }, { file: 0, times: 1 });
  await world.fault("files.list", { status: 500 }, { file: 101 });
  assert.equal((await list(world)).status, 503);
  assert.equal((await list(world)).status, 200);
  assert.deepEqual(
    (await world.log()).map(({ fault, file, segment }) => [file, segment, fault]),
    [
      [0, null, { status: 503 }],
      [0, null, null],
    ],
  );
  assert.deepEqual(
    (await world.faults()).map(({ acted, file, segment }) => [file, segment, acted]),
    [[101, null, 0]],
  );
});

test("an old link stops, and a reset brings it back", async () => {
  await using world = await putilator.openWorld();
  const status = async () => (await fetch(world.video ?? "", { method: "HEAD" })).status;
  assert.equal(await status(), 200);
  await world.expireLinks();
  assert.equal(await status(), 401);
  await world.reset();
  assert.equal(await status(), 200);
});

test("a held request goes on after its release", async () => {
  await using world = await putilator.openWorld();
  await world.fault("files.list", "hold");
  const reply = list(world);

  const deadline = Date.now() + 5000;
  while ((await world.faults())[0]?.waiting !== 1) {
    assert.ok(Date.now() < deadline, "the request never reached the hold");
  }

  assert.equal(await world.release("files.list"), 1);
  assert.equal((await reply).status, 200);
});

test("upload faults report their effects", async () => {
  await using world = await putilator.openWorld();
  const effects: Array<FaultEffect> = [
    "hold",
    "hold_reply",
    "lose_reply",
    { status: 503 },
    { delay_ms: 1 },
    { bytes_per_second: 1 },
    { cut_after: 1 },
    { stall_after: 1 },
    { change_byte: 1 },
    { stop_upload_after: 1 },
  ];

  for (const effect of effects) {
    await world.fault("files.upload", effect);
    assert.deepEqual((await world.faults())[0]?.effect, effect);
  }
});

test("a device signs in with its code, and a person with the account", async () => {
  await using world = await putilator.openWorld();
  await world.setClock(new Date("2026-01-05T12:00:00Z"));
  const address = `${world.url}/v2/oauth2/oob/code`;
  const { code } = (await (await fetch(`${address}?app_id=1`)).json()) as { code: string };
  await world.approve(code);
  const { oauth_token } = (await (await fetch(`${address}/${code}`)).json()) as {
    oauth_token: string | null;
  };
  assert.ok(oauth_token);
  const recovery = await fetch(`${world.url}/v2/two_factor/recovery_codes`, {
    headers: { authorization: `Bearer ${world.token}` },
  });
  assert.ok((await recovery.text()).includes(`"${account.recoveryCode}"`));
  const { status } = await fetch(`${world.url}/v2/oauth2/authorizations/clients/1`, {
    headers: { authorization: `Basic ${btoa(`${account.username}:${account.password}`)}` },
    method: "PUT",
  });
  assert.equal(status, 200);
});

test("says why a call fails", async () => {
  await assert.rejects(putilator.records(), (error: Error) => {
    assert.ok(error instanceof PutilatorError);
    assert.match(error.message, /refused records: this world does not record/);
    assert.match(error.stack ?? "", /emulator\.test\.ts/);

    return true;
  });
  await assert.rejects(putilator.fault("files.nope", "hold"), /putilator operations/);
  const world = await putilator.openWorld();
  await world.close();
  await assert.rejects(world.log(), { message: `putilator does not answer at ${world.url}` });
});

test("a closed world needs no second close", async () => {
  await using world = await putilator.openWorld();
  await world.close();
});

test("a world that ended with its putilator needs no close", async () => {
  await using own = await startPutilator({ program });
  await using _world = await own.openWorld();
  await own.stop();
});

test("says why putilator does not start", async () => {
  const listeners = process.listenerCount("exit");
  await assert.rejects(startPutilator({ program: "/nowhere/putilator" }), /cannot start/);
  await assert.rejects(startPutilator({ program, situation: "nope" }), /ended at its start/);
  assert.equal(process.listenerCount("exit"), listeners);
  assert.throws(() => findProgram("win32-x64"), /and not on win32-x64/);
});

test("putilator ends with the process that started it", async () => {
  const code = `
    const { startPutilator } = await import(${JSON.stringify(new URL("../src/index.ts", import.meta.url).href)});
    console.log((await startPutilator({ program: process.env.PUTILATOR })).url);
    process.exit(0);
  `;
  const run = await promisify(execFile)(process.execPath, ["--input-type=module", "-e", code]);
  const url = run.stdout.trim();
  assert.match(url, /^http/);
  const deadline = Date.now() + 5000;

  while (await fetch(url).catch(() => null)) {
    assert.ok(Date.now() < deadline, "putilator still runs");
  }
});
