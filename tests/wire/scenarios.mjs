// What a `tus` client sees when an upload breaks. Each scenario gets fresh processes and knows
// only addresses, statuses, headers and bytes.

import assert from "node:assert/strict";

import { waitFor } from "./program.mjs";
import { pathOn } from "./wire.mjs";

const MB = 1024 * 1024;
const FOLDER = 101;
const NAME = "Tide.bin";
const TYPE = "application/offset+octet-stream";

/** Bytes that do not repeat, so a lost, moved or doubled piece shows. */
const madeUp = (length) => {
  const bytes = Buffer.alloc(length);
  let state = 0x9e3779b9;

  for (let place = 0; place < length; place += 1) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    bytes[place] = state;
  }

  return bytes;
};

const CONTENT = madeUp(5 * MB + 3);
/** What an old writer sends, so none of its bytes can pass for the right ones. */
const WRONG = Buffer.from(CONTENT.map((byte) => ~byte));

const base64 = (value) => Buffer.from(String(value)).toString("base64");
const signed = (world, headers) => ({
  authorization: `Bearer ${world.token}`,
  "tus-resumable": "1.0.0",
  ...headers,
});

const isTus = (reply) => {
  assert.equal(reply.headers.get("tus-resumable"), "1.0.0", "the version of tus");
  return reply;
};

const begin = async (world, length) => {
  const headers = signed(world, {
    "upload-length": length,
    "upload-metadata": `name ${base64(NAME)},parent_id ${base64(FOLDER)}`,
  });
  const created = isTus(await world.send("POST", "/files/", headers, Buffer.alloc(0)));
  assert.equal(created.status, 201, "the status of a new upload");
  assert.equal(created.headers.get("putio-file-id"), undefined, "a new upload has no file");
  const path = pathOn(world.url, created.headers.get("location"));
  assert.match(path, /^\/files\/[^/?#]+$/);
  return path;
};

const appendHeaders = (world, offset, headers) =>
  signed(world, { "upload-offset": offset, "content-type": TYPE, ...headers });

const patch = async (world, upload, offset, bytes) =>
  isTus(await world.send("PATCH", upload, appendHeaders(world, offset), bytes));

/** Names all bytes and sends none. Returns when the server has given this request the upload. */
const beginPatch = async (world, upload, offset, length) => {
  const headers = { "content-length": length, expect: "100-continue" };
  const writer = world.open("PATCH", upload, appendHeaders(world, offset, headers));
  await writer.continued();
  return writer;
};

const head = async (world, upload) => isTus(await world.send("HEAD", upload, signed(world)));

const offsetOf = async (world, upload, length) => {
  const reply = await head(world, upload);
  assert.equal(reply.status, 200, "the status of HEAD");
  assert.equal(reply.headers.get("upload-length"), String(length), "the length in HEAD");
  assert.equal(reply.headers.get("cache-control"), "no-store");
  const offset = Number(reply.headers.get("upload-offset"));
  assert.ok(Number.isSafeInteger(offset), "HEAD names an offset");
  return { offset, id: reply.headers.get("putio-file-id") };
};

/** Sends the rest in parts. Only the last part makes the file. */
const finish = async (world, upload, content, offset) => {
  let id;

  for (let place = offset; place < content.length; ) {
    const end = Math.min(place + 2 * MB, content.length);
    const reply = await patch(world, upload, place, content.subarray(place, end));
    assert.equal(reply.status, 204, `the status of the part from ${place}`);
    assert.equal(reply.headers.get("upload-offset"), String(end), "the offset after a part");
    id = reply.headers.get("putio-file-id");
    assert.equal(id !== undefined, end === content.length, "only the last part names a file");
    place = end;
  }

  return id;
};

const uploaded = async (world) => {
  const { files } = await world.read(`/v2/files/list?parent_id=${FOLDER}`);
  return files.filter(({ name }) => name === NAME);
};

/** There is one file, and it has exactly these bytes. */
const isOnlyFile = async (world, id, content) => {
  assert.match(String(id), /^\d+$/, "the ID of the file");
  const files = await uploaded(world);
  assert.deepEqual(
    files.map((file) => [String(file.id), file.size]),
    [[String(id), content.length]],
    "one file with all bytes",
  );
  const { file } = await world.read(`/v2/files/${id}`);
  assert.deepEqual([file.name, file.parent_id], [NAME, FOLDER]);
  const bytes = await world.download(id);
  assert.equal(bytes.length, content.length, "the length of the download");
  const place = bytes.equals(content) ? -1 : bytes.findIndex((byte, at) => byte !== content[at]);
  assert.equal(place, -1, "the first wrong byte of the download");
};

/**
 * Starts a writer that sends its first part and then waits. A question can overtake the bytes,
 * and takes the upload away from their writer. So each question gets a new writer.
 */
const beginVisible = (world, upload, sent) =>
  waitFor("HEAD to show bytes of a running request", world.deadline, async (pause) => {
    const writer = await beginPatch(world, upload, 0, CONTENT.length);
    writer.write(CONTENT.subarray(0, sent));
    await new Promise((wake) => setTimeout(wake, pause));
    const { offset, id } = await offsetOf(world, upload, CONTENT.length);
    assert.ok(offset <= sent, `HEAD shows ${offset} bytes of ${sent}`);
    assert.equal(id, undefined, "a part of an upload is no file");

    if (offset === 0) {
      writer.close();
      return undefined;
    }

    return { writer, offset };
  });

const isRefused = (reply, status, what) => {
  assert.equal(reply.status, status, what);
  assert.equal(reply.headers.get("putio-file-id"), undefined, `${what} names no file`);
};

export const scenarios = {
  "an interrupted upload goes on from the last byte that arrived": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    await world.breakAppend({ stop_upload_after: 2 * MB });
    const headers = appendHeaders(world, 0, { "content-length": CONTENT.length });
    const stopped = world.open("PATCH", upload, headers);
    stopped.write(CONTENT);
    assert.equal((await stopped.rest()).length, 0, "a stopped upload gets no reply");

    const { offset, id: early } = await offsetOf(world, upload, CONTENT.length);
    assert.equal(offset, 2 * MB, "the offset after an interruption");
    assert.equal(early, undefined);
    assert.deepEqual(await uploaded(world), []);

    const id = await finish(world, upload, CONTENT, offset);
    await isOnlyFile(world, id, CONTENT);
    const last = await offsetOf(world, upload, CONTENT.length);
    assert.deepEqual(last, { offset: CONTENT.length, id });
    const more = await patch(world, upload, CONTENT.length, Buffer.from("x"));
    assert.equal(more.status, 413, "a byte after the end");
    await isOnlyFile(world, id, CONTENT);
  },

  "HEAD shows the bytes of a request that still runs": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    const { writer, offset } = await beginVisible(world, upload, MB);
    // The client goes away without a word and comes back.
    writer.close();
    assert.deepEqual(await uploaded(world), []);
    const again = await offsetOf(world, upload, CONTENT.length);
    assert.equal(again.offset, offset, "the offset after the client left");
    await isOnlyFile(world, await finish(world, upload, CONTENT, offset), CONTENT);
  },

  "HEAD takes the upload away from the old writer": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    const { writer: old, offset } = await beginVisible(world, upload, MB);
    // Nobody else writes so far, so only HEAD can have taken the upload away.
    old.write(WRONG.subarray(MB));
    isRefused(isTus(await old.reply("PATCH")), 409, "the old writer after HEAD");
    const after = await offsetOf(world, upload, CONTENT.length);
    assert.equal(after.offset, offset, "the offset after the old writer");
    await isOnlyFile(world, await finish(world, upload, CONTENT, after.offset), CONTENT);
  },

  "a newer PATCH takes the upload away from the old writer": async (start) => {
    const { first: world } = await start();
    const content = Buffer.from("abcde");
    const upload = await begin(world, content.length);
    // No Content-Length, so the server cannot know that this request is not whole.
    const chunked = { "transfer-encoding": "chunked" };
    const old = world.open("PATCH", upload, appendHeaders(world, 0, chunked));
    old.write("3\r\nabc\r\n");
    // The offset is wrong until these bytes are there. A wrong offset takes nothing away.
    const done = await waitFor("the first bytes", world.deadline, async () => {
      const reply = await patch(world, upload, 3, content.subarray(3));
      return reply.status === 409 ? undefined : reply;
    });
    assert.equal(done.status, 204, "the status of the new writer");
    assert.equal(done.headers.get("upload-offset"), "5");
    const id = done.headers.get("putio-file-id");

    old.write("2\r\nXY\r\n0\r\n\r\n");
    isRefused(isTus(await old.reply("PATCH")), 409, "the old writer after PATCH");
    await isOnlyFile(world, id, content);
  },

  "a wrong offset does not take the upload away": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    const writer = await beginPatch(world, upload, 0, CONTENT.length);

    for (const offset of [1, CONTENT.length]) {
      const wrong = await patch(world, upload, offset, Buffer.from("x"));
      isRefused(wrong, 409, "a wrong offset");
    }

    writer.write(CONTENT);
    const reply = isTus(await writer.reply("PATCH"));
    assert.equal(reply.status, 204, "the writer after a wrong offset");
    await isOnlyFile(world, reply.headers.get("putio-file-id"), CONTENT);
  },

  "a lost final reply leaves one whole file before HEAD": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    await world.breakAppend("lose_reply");
    const headers = appendHeaders(world, 0, { "content-length": CONTENT.length });
    const lost = world.open("PATCH", upload, headers);
    lost.write(CONTENT);
    assert.equal((await lost.rest()).length, 0, "a lost reply has no bytes");

    // Nobody asked for the offset so far, so the file is there without that help.
    const [file] = await uploaded(world);
    assert.ok(file, "the file is there before HEAD");
    const id = String(file.id);
    await isOnlyFile(world, id, CONTENT);

    const found = await offsetOf(world, upload, CONTENT.length);
    assert.deepEqual(found, { offset: CONTENT.length, id }, "HEAD names the same file");
    await isOnlyFile(world, id, CONTENT);
  },

  "a repeated part adds nothing": async (start) => {
    const { first: world } = await start();
    const upload = await begin(world, CONTENT.length);
    const part = CONTENT.subarray(0, MB);
    await world.breakAppend("lose_reply");
    const headers = appendHeaders(world, 0, { "content-length": MB });
    const lost = world.open("PATCH", upload, headers);
    lost.write(part);
    assert.equal((await lost.rest()).length, 0, "a lost reply has no bytes");
    isRefused(await patch(world, upload, 0, part), 409, "a part that arrived before");
    const { offset } = await offsetOf(world, upload, CONTENT.length);
    assert.equal(offset, MB, "the offset after a repeated part");

    const id = await finish(world, upload, CONTENT, offset);
    const repeated = await patch(world, upload, 0, CONTENT);
    assert.equal(repeated.status, 409, "a whole upload that arrived before");
    const empty = await patch(world, upload, CONTENT.length, Buffer.alloc(0));
    assert.equal(empty.status, 204, "nothing more at the end");
    assert.equal(empty.headers.get("putio-file-id"), id, "the end names the same file");
    await isOnlyFile(world, id, CONTENT);
  },

  "a reset forgets every upload": async (start) => {
    const { first: world } = await start();
    const names = (list) => list.files.map(({ id, name }) => [id, name]);
    const list = async () => names(await world.read(`/v2/files/list?parent_id=${FOLDER}`));
    const before = await list();
    const done = await begin(world, 3);
    await isOnlyFile(world, await finish(world, done, Buffer.from("abc"), 0), Buffer.from("abc"));
    const half = await begin(world, 3);
    assert.equal((await patch(world, half, 0, Buffer.from("a"))).status, 204);
    const open = await begin(world, 3);
    const writer = await beginPatch(world, open, 0, 3);
    await world.breakAppend("lose_reply");

    await world.reset();
    const ended = isTus(await writer.reply("PATCH"));
    assert.equal(ended.status, 503, "a request that ran during the reset");
    assert.equal(JSON.parse(ended.body).error_type, "PUTEMU_RESET");
    assert.deepEqual(await list(), before, "the files after a reset");

    // As many as before, so an address made of a count alone would come back.
    const fresh = [await begin(world, 3), await begin(world, 3), await begin(world, 3)];

    for (const old of [done, half, open]) {
      assert.equal((await head(world, old)).status, 404, "HEAD of an upload before the reset");

      for (const offset of [0, 1]) {
        const reply = await patch(world, old, offset, Buffer.from("b"));
        assert.equal(reply.status, 404, "PATCH of an upload before the reset");
      }
    }

    for (const upload of fresh) {
      assert.equal((await offsetOf(world, upload, 3)).offset, 0, "a new upload stays empty");
    }

    // A reply also shows that the reset removed the fault.
    const content = Buffer.from("new");
    await isOnlyFile(world, await finish(world, fresh[0], content, 0), content);
  },

  "worlds and processes share no upload": async (start) => {
    const one = await start();
    const two = await start();
    const { first: world } = one;
    const sibling = await world.world();
    const others = [sibling, two.first];
    assert.equal(new Set([world.port, ...others.map(({ port }) => port)]).size, 3);
    const byNumber = (left, right) => left - right;
    const ports = [world.port, sibling.port].sort(byNumber);
    assert.deepEqual(one.cachedPorts().sort(byNumber), ports, "the cache of a process");
    assert.deepEqual(two.cachedPorts(), [two.first.port], "the cache of a process");

    const upload = await begin(world, 3);
    assert.equal((await patch(world, upload, 0, Buffer.from("a"))).status, 204);
    const foreign = { authorization: `Bearer ${sibling.token}`, "tus-resumable": "1.0.0" };
    const refused = await world.send("HEAD", upload, foreign);
    assert.equal(refused.status, 401, "the token of another world");
    await world.breakAppend({ status: 503 });

    for (const other of others) {
      const own = await begin(other, 3);
      assert.equal((await head(other, upload)).status, 404, "HEAD of a foreign upload");

      for (const offset of [0, 1]) {
        const reply = await patch(other, upload, offset, Buffer.from("X"));
        assert.equal(reply.status, 404, "PATCH of a foreign upload");
      }

      const content = Buffer.from("own");
      await isOnlyFile(other, await finish(other, own, content, 0), content);
      await other.reset();
      assert.deepEqual(await uploaded(other), []);
    }

    const broken = await patch(world, upload, 1, Buffer.from("bc"));
    assert.equal(broken.status, 503, "the fault stays in its world");
    assert.deepEqual(await uploaded(world), []);
    assert.equal((await offsetOf(world, upload, 3)).offset, 1, "the offset after other resets");
    const content = Buffer.from("abc");
    await isOnlyFile(world, await finish(world, upload, content, 1), content);
  },
};
