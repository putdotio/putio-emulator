// Tests the tests. Every scenario passes against a made-up program that keeps the rules, and
// fails for the right reason against one that breaks them. No real program runs here.

import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { Program, executable, run } from "./program.mjs";
import { scenarios } from "./scenarios.mjs";
import { Connection, loopbackPort, pathOn, requestHead } from "./wire.mjs";

/** Short, because some defects show only as silence. */
const SHORT = 1500;
const timeout = 60_000;
const fixture = (defect) => [
  process.execPath,
  fileURLToPath(new URL("fixture.mjs", import.meta.url)),
  ...(defect ? [defect] : []),
];

const INTERRUPTED = "an interrupted upload goes on from the last byte that arrived";
const VISIBLE = "HEAD shows the bytes of a request that still runs";
const HEAD_TAKES = "HEAD takes the upload away from the old writer";
const PATCH_TAKES = "a newer PATCH takes the upload away from the old writer";
const WRONG_OFFSET = "a wrong offset does not take the upload away";
const LOST = "a lost final reply leaves one whole file before HEAD";
const REPEATED = "a repeated part adds nothing";
const RESET = "a reset forgets every upload";
const APART = "worlds and processes share no upload";

/** Each defect, a scenario that has to catch it, and what that scenario has to say. */
const controls = [
  ["interruption-loses-bytes", INTERRUPTED, /the offset after an interruption/],
  ["last-byte-is-wrong", INTERRUPTED, /the first wrong byte of the download/],
  ["head-hides-running-bytes", VISIBLE, /HEAD to show bytes of a running request/],
  ["last-byte-is-wrong", VISIBLE, /the first wrong byte of the download/],
  ["head-keeps-old-writer", HEAD_TAKES, /the old writer after HEAD/],
  ["old-bytes-land", HEAD_TAKES, /the offset after the old writer/],
  ["old-writer-hears-success", HEAD_TAKES, /the old writer after HEAD/],
  ["old-writer-hears-success", PATCH_TAKES, /the old writer after PATCH/],
  ["old-writer-hears-file", PATCH_TAKES, /the old writer after PATCH names no file/],
  ["wrong-offset-takes-turn", WRONG_OFFSET, /the writer after a wrong offset/],
  ["lost-reply-makes-no-file", LOST, /the file is there before HEAD/],
  ["head-makes-another-file", LOST, /HEAD names the same file/],
  ["last-byte-is-wrong", LOST, /the first wrong byte of the download/],
  ["repeat-is-accepted", REPEATED, /a part that arrived before/],
  ["lost-part-is-forgotten", REPEATED, /a part that arrived before/],
  ["reset-keeps-files", RESET, /the files after a reset/],
  ["reset-keeps-uploads", RESET, /HEAD of an upload before the reset/],
  ["addresses-repeat", RESET, /HEAD of an upload before the reset/],
  ["reset-ignores-requests", RESET, /waited \d+ ms for a reply/],
  ["worlds-share-uploads", APART, /HEAD of a foreign upload/],
  ["addresses-repeat", APART, /HEAD of a foreign upload/],
  ["any-token-works", APART, /the token of another world/],
  ["fault-breaks-every-world", APART, /the status of the part from 0|PATCH of a foreign upload/],
];

for (const [name, scenario] of Object.entries(scenarios)) {
  test(`passes without a defect: ${name}`, { timeout }, () => run(fixture(), scenario));
}

for (const [defect, name, message] of controls) {
  test(`${defect} fails: ${name}`, { timeout }, () =>
    assert.rejects(run(fixture(defect), scenarios[name], SHORT), message),
  );
}

test("every scenario has a control", () => {
  const caught = new Set(controls.map(([, name]) => name));
  assert.deepEqual([...caught].sort(), Object.keys(scenarios).sort());
});

for (const [defect, message] of [
  ["start-is-silent", /waited \d+ ms for the first line/],
  ["start-leads-away", /not an address on 127\.0\.0\.1/],
  ["start-is-no-json", /is not JSON/],
  ["start-fails", /ended at its start: 4\na made-up reason/],
  ["stop-does-nothing", /waited \d+ ms for the program to stop/],
  ["stop-fails", /exit code 7/],
]) {
  test(`${defect} is an error`, { timeout }, () =>
    assert.rejects(
      run(fixture(defect), (start) => start(), SHORT),
      message,
    ),
  );
}

test("a program gets nothing of the caller and leaves nothing", { timeout }, async () => {
  process.env.PUTEMU_WIRE_LEAK = "1";

  try {
    const program = await Program.start(fixture(), SHORT);
    assert.deepEqual(program.cachedPorts(), [program.first.port]);
    await program.stop();
    assert.equal(existsSync(program.folder), false);
  } finally {
    delete process.env.PUTEMU_WIRE_LEAK;
  }
});

test("a failed scenario ends its program and keeps its error", { timeout }, async () => {
  let program;
  const scenario = async (start) => {
    program = await start();
    throw new Error("made up");
  };
  await assert.rejects(run(fixture("stop-does-nothing"), scenario, SHORT), /^Error: made up$/);
  assert.equal(existsSync(program.folder), false);
  await assert.rejects(program.first.send("GET", "/"), /ECONNREFUSED/);
});

test("a run names exactly one program by its whole path", () => {
  const folder = mkdtempSync(join(tmpdir(), "putemu-wire-"));
  const file = join(folder, "program");

  try {
    writeFileSync(file, "", { mode: 0o600 });
    assert.throws(() => executable({}), /set either/);
    assert.throws(() => executable({ PUTILATOR: file, PUTEMU: file }), /set either/);
    assert.throws(() => executable({ PUTEMU: "putemu" }), /not an absolute path/);
    assert.throws(() => executable({ PUTEMU: folder }), /not a file/);
    assert.throws(() => executable({ PUTEMU: file }), { code: "EACCES" });
    chmodSync(file, 0o700);
    assert.equal(executable({ PUTEMU: file }), file);
    assert.equal(executable({ PUTILATOR: file }), file);
  } finally {
    rmSync(folder, { recursive: true });
  }
});

test("only 127.0.0.1 is an address", () => {
  assert.equal(loopbackPort("http://127.0.0.1:7888"), 7888);

  for (const url of [
    undefined,
    "http://127.0.0.1",
    "http://127.0.0.1:0",
    "http://127.0.0.1:65536",
    "http://127.0.0.1:80@example.com",
    "http://localhost:80",
    "http://0.0.0.0:80",
    "http://192.0.2.1:80",
    "https://127.0.0.1:80",
  ]) {
    assert.throws(() => loopbackPort(url), /not an address/, String(url));
  }

  const origin = "http://127.0.0.1:80";
  assert.equal(pathOn(origin, `${origin}/files/1`), "/files/1");

  for (const url of [
    undefined,
    "/files/1",
    "http://127.0.0.1:801/x",
    "http://example.com/",
    `${origin}/a b`,
  ]) {
    assert.throws(() => pathOn(origin, url), /leads away/, String(url));
  }

  assert.throws(() => requestHead(80, "GET", "/", { x: "a\r\nb: c" }), /line break/);
});

/** Connects to a server that sends this text and then ends, or stays silent. */
const hear = async (text, staysOpen, ask) => {
  const sockets = [];
  const server = net.createServer((socket) => {
    sockets.push(socket);
    socket.on("error", () => {});
    socket.write(text);

    if (!staysOpen) {
      socket.end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));

  try {
    return await ask(new Connection(server.address().port, 200));
  } finally {
    for (const socket of sockets) {
      socket.destroy();
    }

    await new Promise((resolve) => server.close(resolve));
  }
};

test("the client reads one whole reply", { timeout }, async () => {
  const text = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\nA: 1\r\n\r\nok";
  const reply = await hear(text, true, (connection) => connection.reply("GET"));
  assert.deepEqual([reply.status, String(reply.body), reply.headers.get("a")], [200, "ok", "1"]);
  const head = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n";
  assert.equal((await hear(head, true, (connection) => connection.reply("HEAD"))).status, 200);
});

for (const [name, text, staysOpen, message] of [
  ["nothing", "", false, /without a whole reply/],
  ["silence", "", true, /waited 200 ms for a reply/],
  ["half a head", "HTTP/1.1 200 OK\r\nContent-", false, /without a whole reply/],
  ["a short body", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab", false, /2 bytes and names 3/],
  ["a late body", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab", true, /the rest of a reply/],
  ["a long body", "HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nab", false, /2 bytes and names 1/],
  ["no length", "HTTP/1.1 200 OK\r\n\r\n", false, /needs a reply with a Content-Length/],
  ["a huge length", "HTTP/1.1 200 OK\r\nContent-Length: 99999999\r\n\r\n", true, /more than/],
  ["a huge head", `HTTP/1.1 200 OK\r\nA: ${"a".repeat(70_000)}`, true, /the head of a reply has/],
  ["another protocol", "SSH-2.0-x\r\n\r\n", true, /not an HTTP\/1\.1 reply/],
]) {
  test(`${name} is no reply`, { timeout }, () =>
    assert.rejects(
      hear(text, staysOpen, (connection) => connection.reply("GET")),
      message,
    ),
  );
}

test("a connection that stays open is no lost reply", { timeout }, async () => {
  await assert.rejects(
    hear("", true, (connection) => connection.rest()),
    /waited 200 ms for the end of the connection/,
  );
  assert.equal((await hear("", false, (connection) => connection.rest())).length, 0);
});

test("a final reply is no 100 Continue", { timeout }, () =>
  assert.rejects(
    hear("HTTP/1.1 409 Conflict\r\n\r\n", true, (connection) => connection.continued()),
    /expected 100 Continue, got 409/,
  ),
);
