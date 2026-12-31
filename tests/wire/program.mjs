// Starts the program under test with a home, a cache and a port of its own, and always ends it.

import { spawn } from "node:child_process";
import { accessSync, constants, mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";

import { Connection, WireError, loopbackPort, pathOn, requestHead } from "./wire.mjs";

const LINE_LIMIT = 64 * 1024;
const ERROR_LIMIT = 4 * 1024;
export const DEADLINE = 10_000;

/** The program to test. There is no default, so a run never tests another one by accident. */
export const executable = (env) => {
  const given = ["PUTILATOR", "PUTEMU"].filter((name) => env[name]);

  if (given.length !== 1) {
    throw new Error("set either PUTILATOR or PUTEMU to the absolute path of the program");
  }

  const [name] = given;
  const path = env[name];

  if (!isAbsolute(path)) {
    throw new Error(`${name} is not an absolute path: ${path}`);
  }

  if (!statSync(path).isFile()) {
    throw new Error(`${name} is not a file: ${path}`);
  }

  accessSync(path, constants.X_OK);
  return path;
};

const running = new Set();
const killAll = () => {
  for (const child of running) {
    child.kill("SIGKILL");
  }
};

process.once("exit", killAll);

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.once(signal, () => process.exit(1));
}

const within = async (promise, deadline, what) => {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`waited ${deadline} ms for ${what}`)), deadline);
  });

  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
};

/** Asks again until there is an answer. */
export const waitFor = async (what, deadline, ask) => {
  const end = performance.now() + deadline;

  for (let pause = 1; ; pause = Math.min(pause * 2, 50)) {
    const answer = await ask(pause);

    if (answer !== undefined) {
      return answer;
    }

    if (performance.now() > end) {
      throw new Error(`waited ${deadline} ms for ${what}`);
    }

    await new Promise((wake) => setTimeout(wake, pause));
  }
};

/** One put.io of the program, with its own port, token and data. */
export class World {
  #program;
  #secret;

  constructor(program, started) {
    for (const name of ["url", "token", "secret"]) {
      if (typeof started?.[name] !== "string") {
        throw new Error(`the program does not say its ${name}`);
      }
    }

    this.#program = program;
    this.#secret = started.secret;
    this.url = started.url;
    this.token = started.token;
    this.port = loopbackPort(started.url);
  }

  get deadline() {
    return this.#program.deadline;
  }

  /** Sends the head of a request and leaves the connection open. */
  open(method, path, headers) {
    const connection = this.#program.connect(this.port);
    connection.write(requestHead(this.port, method, path, headers));
    return connection;
  }

  async send(method, path, headers = {}, body) {
    const length = body === undefined ? {} : { "content-length": body.length };
    const connection = this.open(method, path, { ...headers, ...length });

    if (body?.length) {
      connection.write(body);
    }

    return connection.reply(method);
  }

  async control(name, body = {}) {
    const headers = {
      authorization: `Bearer ${this.#secret}`,
      "content-type": "application/json",
    };
    const reply = await this.send(
      "POST",
      `/_putemu/${name}`,
      headers,
      Buffer.from(JSON.stringify(body)),
    );

    if (reply.status !== 200) {
      throw new Error(`the control ${name} got ${reply.status}: ${reply.body}`);
    }

    return JSON.parse(reply.body);
  }

  reset() {
    return this.control("reset");
  }

  /** Breaks the next request that adds bytes to an upload. */
  breakAppend(effect) {
    return this.control("fault", { operation: "uploads.append", effect, times: 1 });
  }

  /** Makes another world in the same process. */
  async world() {
    return new World(this.#program, await this.control("world"));
  }

  async read(path) {
    const reply = await this.send("GET", path, { authorization: `Bearer ${this.token}` });

    if (reply.status !== 200) {
      throw new Error(`GET ${path} got ${reply.status}: ${reply.body}`);
    }

    return JSON.parse(reply.body);
  }

  /** The bytes of a file, by the redirect that a client follows. */
  async download(id) {
    const headers = { authorization: `Bearer ${this.token}` };
    const first = await this.send("GET", `/v2/files/${id}/download`, headers);

    if (first.status !== 302) {
      throw new Error(`the download of ${id} got ${first.status}`);
    }

    const second = await this.send("GET", pathOn(this.url, first.headers.get("location")));

    if (second.status !== 200) {
      throw new Error(`the content of ${id} got ${second.status}`);
    }

    return second.body;
  }
}

export class Program {
  #child;
  #ended;
  #errors = "";
  #connections = new Set();

  /** `command` is the program and what comes before its own arguments. */
  static async start(command, deadline = DEADLINE) {
    const program = new Program(command, deadline);

    try {
      program.first = new World(program, await program.#started());
      return program;
    } catch (error) {
      await program.kill();
      throw new Error(`${error.message}${program.#errors && `\n${program.#errors}`}`, {
        cause: error,
      });
    }
  }

  constructor([path, ...before], deadline) {
    this.deadline = deadline;
    this.folder = mkdtempSync(join(tmpdir(), "putemu-wire-"));
    this.#child = spawn(path, [...before, "--json", "--port", "0", "start"], {
      cwd: this.folder,
      // Nothing of the caller, such as a proxy, a token or the real cache.
      env: { HOME: this.folder, TMPDIR: this.folder, XDG_CACHE_HOME: this.folder },
      stdio: ["ignore", "pipe", "pipe"],
    });
    running.add(this.#child);

    this.#ended = new Promise((resolve) => {
      const end = (result) => {
        running.delete(this.#child);
        resolve(result);
      };

      this.#child.once("error", (error) => end({ error }));
      this.#child.once("exit", (code, signal) => end({ code, signal }));
    });

    this.#child.stderr.on("data", (chunk) => {
      this.#errors = (this.#errors + chunk).slice(-ERROR_LIMIT);
    });
  }

  connect(port) {
    const connection = new Connection(port, this.deadline);
    this.#connections.add(connection);
    return connection;
  }

  /** The ports that the program wrote into its cache. */
  cachedPorts() {
    return readdirSync(join(this.folder, "putemu")).map((name) => Number(name.split(".")[0]));
  }

  /** Stops it like a person does. */
  async stop() {
    this.#closeConnections();
    this.#child.kill("SIGTERM");

    try {
      const { code, signal, error } = await within(this.#ended, this.deadline, "the program to stop");

      if (code !== 0) {
        const how = error?.message ?? signal ?? `exit code ${code}`;
        throw new Error(`the program ended with ${how}\n${this.#errors}`);
      }
    } finally {
      await this.kill();
    }
  }

  async kill() {
    this.#closeConnections();
    this.#child.kill("SIGKILL");
    await within(this.#ended, this.deadline, "the program to die");
    rmSync(this.folder, { recursive: true, force: true });
  }

  #closeConnections() {
    for (const connection of this.#connections) {
      connection.close();
    }

    this.#connections.clear();
  }

  /** The first line of the program says how to use it. The rest is read and forgotten. */
  #started() {
    const line = new Promise((resolve, reject) => {
      let text = "";

      this.#child.stdout.on("data", (chunk) => {
        if (text === undefined) {
          return;
        }

        text += chunk;

        if (text.includes("\n")) {
          resolve(text.slice(0, text.indexOf("\n")));
          text = undefined;
        } else if (text.length > LINE_LIMIT) {
          reject(new WireError("the first line of the program has no end"));
          text = undefined;
        }
      });

      this.#ended.then(({ code, signal, error }) =>
        reject(new Error(`the program ended at its start: ${error?.message ?? signal ?? code}`)),
      );
    });

    return within(line, this.deadline, "the first line of the program").then((text) => {
      try {
        return JSON.parse(text);
      } catch (cause) {
        throw new Error("the first line of the program is not JSON", { cause });
      }
    });
  }
}

/** Gives a scenario fresh processes, and ends all of them. */
export const run = async (command, scenario, deadline = DEADLINE) => {
  const programs = [];
  const start = async () => {
    const program = await Program.start(command, deadline);
    programs.push(program);
    return program;
  };

  try {
    await scenario(start);
  } catch (error) {
    await Promise.allSettled(programs.map((program) => program.kill()));
    throw error;
  }

  const stopped = await Promise.allSettled(programs.map((program) => program.stop()));
  const failed = stopped.find(({ status }) => status === "rejected");

  if (failed) {
    throw failed.reason;
  }
};
