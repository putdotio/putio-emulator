// A made-up stand-in for the program, only for self.test.mjs. It answers just enough for the
// scenarios, and breaks one rule when it starts with the name of a defect. It says nothing
// about how the real program works, and passing against it proves nothing about that program.

import { randomBytes } from "node:crypto";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";

const [defect = "none"] = process.argv.slice(2);
const has = (name) => defect === name;
const cache = join(process.env.XDG_CACHE_HOME, "putemu");
const secret = randomBytes(8).toString("hex");
const worlds = [];
const cached = [];

const reset = (world) => {
  const { files, uploads } = world;
  world.life = has("addresses-repeat") ? "life" : randomBytes(8).toString("hex");
  world.files = has("reset-keeps-files") && files ? files : new Map();
  world.uploads = has("reset-keeps-uploads") && uploads ? uploads : new Map();
  world.count = has("reset-keeps-uploads") ? (world.count ?? 0) : 0;
  world.fault = undefined;

  if (!has("reset-ignores-requests")) {
    for (const end of world.running ?? []) {
      end();
    }
  }

  world.running = new Set();
};

const answer = (response, status, headers = {}, body = "") => {
  response.writeHead(status, { "content-length": Buffer.byteLength(body), ...headers });
  response.end(body);
};
const json = (response, status, body) => answer(response, status, {}, JSON.stringify(body));

const make = (world, upload) => {
  const bytes = Buffer.concat(upload.pieces);

  if (has("last-byte-is-wrong") && bytes.length) {
    bytes[bytes.length - 1] ^= 1;
  }

  const id = 5000 + world.files.size;
  world.files.set(id, { id, name: upload.name, parent_id: upload.parent, bytes });
  upload.file = id;
};

const complete = (world, upload) => {
  if (upload.file === undefined && upload.offset === upload.length) {
    make(world, upload);
  }
};

const fileHeader = ({ file }) => (file === undefined ? {} : { "putio-file-id": file });

const create = (world, request, response) => {
  const fields = Object.fromEntries(
    request.headers["upload-metadata"].split(",").map((field) => {
      const [name, value] = field.split(" ");
      return [name, Buffer.from(value, "base64").toString()];
    }),
  );
  world.count += 1;
  const path = `/files/${world.life}-${world.count}`;
  world.uploads.set(path, {
    name: fields.name,
    parent: Number(fields.parent_id),
    length: Number(request.headers["upload-length"]),
    pieces: [],
    offset: 0,
    shown: 0,
    turn: 0,
  });
  answer(response, 201, { location: `${world.url}${path}` });
};

const offset = (world, upload, response) => {
  if (!has("head-keeps-old-writer")) {
    upload.turn += 1;
  }

  if (has("head-hides-running-bytes") && upload.shown === 0) {
    Object.assign(upload, { pieces: [], offset: 0 });
  }

  if (has("head-makes-another-file") && upload.file !== undefined) {
    make(world, upload);
  }

  complete(world, upload);
  answer(response, 200, {
    "upload-offset": upload.offset,
    "upload-length": upload.length,
    "cache-control": "no-store",
    ...fileHeader(upload),
  });
};

const refuseAll = (request, response, status, headers = {}) => {
  request.resume();
  request.once("end", () => answer(response, status, headers));
};

const append = (world, upload, request, response) => {
  const from = Number(request.headers["upload-offset"]);
  const length = Number(request.headers["content-length"] ?? Infinity);
  const { fault } = world;

  if (fault?.status) {
    world.fault = undefined;
    refuseAll(request, response, fault.status);
    return;
  }

  if (from !== upload.offset) {
    if (has("wrong-offset-takes-turn")) {
      upload.turn += 1;
    }

    if (!has("repeat-is-accepted") || from !== 0) {
      refuseAll(request, response, 409);
      return;
    }

    Object.assign(upload, { offset: 0, pieces: [], file: undefined });
  }

  upload.turn += 1;
  const { turn } = upload;
  const isOld = () => turn !== upload.turn;
  const stopsAt = fault?.stop_upload_after < length ? fault.stop_upload_after : Infinity;
  let arrived = 0;
  let isTooLong = false;
  let hasEnded = false;

  const end = () => {
    hasEnded = true;
    answer(response, 503, {}, JSON.stringify({ error_type: "PUTEMU_RESET" }));
  };
  world.running.add(end);
  request.once("close", () => world.running.delete(end));

  if (request.headers.expect) {
    response.writeContinue();
  }

  request.on("data", (all) => {
    const piece = all.subarray(0, stopsAt - arrived);
    arrived += piece.length;
    isTooLong ||= !isOld() && upload.offset + piece.length > upload.length;

    if (!hasEnded && !isTooLong && (!isOld() || has("old-bytes-land"))) {
      upload.pieces.push(piece);
      upload.offset += piece.length;
    }

    if (arrived === stopsAt) {
      world.fault = undefined;

      if (has("interruption-loses-bytes")) {
        Object.assign(upload, { pieces: [], offset: 0 });
      }

      request.socket.destroy();
    }
  });

  request.once("end", () => {
    if (hasEnded) {
      return;
    }

    if (isTooLong) {
      answer(response, 413);
      return;
    }

    if (isOld() && !has("old-writer-hears-success")) {
      answer(response, 409, has("old-writer-hears-file") ? fileHeader(upload) : {});
      return;
    }

    const isLost = fault === "lose_reply";
    upload.shown = upload.offset;

    if (!isLost || !has("lost-reply-makes-no-file")) {
      complete(world, upload);
    }

    if (isLost) {
      world.fault = undefined;

      if (has("lost-part-is-forgotten") && upload.offset < upload.length) {
        Object.assign(upload, { pieces: [], offset: 0 });
      }

      request.socket.destroy();
      return;
    }

    answer(response, 204, { "upload-offset": upload.offset, ...fileHeader(upload) });
  });
};

const readFiles = (world, url, response) => {
  const show = ({ bytes, ...file }) => ({ ...file, size: bytes.length });
  const [, kind, id] = /^(\/v2\/files|\/download)\/(\d+|list)/.exec(url.pathname) ?? [];
  const file = world.files.get(Number(id));

  if (id === "list") {
    const parent = Number(url.searchParams.get("parent_id"));
    const files = [...world.files.values()].filter((it) => it.parent_id === parent);
    json(response, 200, { files: files.map(show) });
  } else if (!file) {
    json(response, 404, {});
  } else if (kind === "/download") {
    answer(response, 200, {}, file.bytes);
  } else if (url.pathname.endsWith("/download")) {
    answer(response, 302, { location: `${world.url}/download/${id}?oauth_token=${world.token}` });
  } else {
    json(response, 200, { file: show(file) });
  }
};

const control = async (world, name, request, response) => {
  if (request.headers.authorization !== `Bearer ${secret}`) {
    json(response, 403, {});
    return;
  }

  const body = JSON.parse(Buffer.concat(await request.toArray()));

  if (name === "world") {
    json(response, 200, await open());
    return;
  }

  if (name === "reset") {
    reset(world);
  } else {
    for (const broken of has("fault-breaks-every-world") ? worlds : [world]) {
      broken.fault = body.effect;
    }
  }

  json(response, 200, { done: true });
};

const handle = (world) => (request, response) => {
  request.on("error", () => {});
  const url = new URL(request.url, world.url);
  const token = request.headers.authorization?.split(" ")[1] ?? url.searchParams.get("oauth_token");

  if (url.pathname.startsWith("/_putemu/")) {
    void control(world, url.pathname.slice("/_putemu/".length), request, response);
    return;
  }

  if (url.pathname.startsWith("/files/")) {
    response.setHeader("tus-resumable", "1.0.0");
  }

  if (token !== world.token && !has("any-token-works")) {
    refuseAll(request, response, 401);
    return;
  }

  if (!url.pathname.startsWith("/files/")) {
    readFiles(world, url, response);
    return;
  }

  if (request.method === "POST") {
    create(world, request, response);
    return;
  }

  const places = has("worlds-share-uploads") ? worlds : [world];
  const upload = places.map(({ uploads }) => uploads.get(url.pathname)).find(Boolean);

  if (!upload) {
    refuseAll(request, response, 404);
  } else if (request.method === "HEAD") {
    offset(world, upload, response);
  } else {
    append(world, upload, request, response);
  }
};

const open = async () => {
  const world = { token: `made-up-${worlds.length + 1}` };
  reset(world);
  worlds.push(world);
  const server = http.createServer(handle(world));
  server.on("checkContinue", handle(world));
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  world.url = `http://127.0.0.1:${port}`;
  mkdirSync(cache, { recursive: true });
  const file = join(cache, `${port}.json`);
  writeFileSync(file, "{}");
  cached.push(file);
  return { url: world.url, token: world.token, secret };
};

// A child without its test must not stay.
setTimeout(() => process.exit(3), 60_000).unref();

process.on("SIGTERM", () => {
  if (has("stop-does-nothing")) {
    return;
  }

  for (const file of cached) {
    rmSync(file);
  }

  process.exit(has("stop-fails") ? 7 : 0);
});

if (process.env.PUTEMU_WIRE_LEAK) {
  throw new Error("the environment of the caller is here");
}

if (has("start-fails")) {
  process.stderr.write("a made-up reason\n");
  process.exit(4);
}

const started = await open();

if (has("start-is-silent")) {
  started.url = undefined;
} else if (has("start-leads-away")) {
  started.url = "http://192.0.2.1:80";
} else if (has("start-is-no-json")) {
  process.stdout.write("hello\n");
}

if (!has("start-is-silent")) {
  process.stdout.write(`${JSON.stringify(started)}\n`);
}
