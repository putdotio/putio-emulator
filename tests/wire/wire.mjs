// A small HTTP client on a raw socket. A test can stop in the middle of a request, and can tell
// a lost reply from a silent connection. It talks to 127.0.0.1 and nothing else.

import net from "node:net";

const HEAD_LIMIT = 64 * 1024;
const REPLY_LIMIT = 16 * 1024 * 1024;
const INTERIM_LIMIT = 5;
/** How a system says that the other side has gone. */
const GONE = new Set(["ECONNRESET", "EPIPE"]);

export class WireError extends Error {}

/** The port of an address. Every other host is refused, also names of this machine. */
export const loopbackPort = (url) => {
  const port = Number(/^http:\/\/127\.0\.0\.1:([1-9]\d{0,4})$/.exec(url)?.[1]);

  if (!(port <= 65_535)) {
    throw new WireError(`not an address on 127.0.0.1: ${url}`);
  }

  return port;
};

/** The path of an address that a reply named. It has to stay on the same port. */
export const pathOn = (origin, url) => {
  if (typeof url !== "string" || !url.startsWith(`${origin}/`) || /[\s\x00-\x1f]/.test(url)) {
    throw new WireError(`a reply leads away from ${origin}: ${url}`);
  }

  return url.slice(origin.length);
};

const parseHead = (text) => {
  const [first, ...lines] = text.split("\r\n");
  const status = Number(/^HTTP\/1\.1 (\d{3})(?: |$)/.exec(first)?.[1]);

  if (!status) {
    throw new WireError(`not an HTTP/1.1 reply: ${JSON.stringify(first.slice(0, 80))}`);
  }

  const headers = new Map();

  for (const line of lines) {
    const colon = line.indexOf(":");
    const name = line.slice(0, colon).toLowerCase();

    if (colon < 1 || (name === "content-length" && headers.has(name))) {
      throw new WireError(`a broken header: ${JSON.stringify(line.slice(0, 80))}`);
    }

    const value = line.slice(colon + 1).trim();
    headers.set(name, headers.has(name) ? `${headers.get(name)}, ${value}` : value);
  }

  return { status, headers };
};

export class Connection {
  #socket;
  #deadline;
  #chunks = [];
  #size = 0;
  #hasEnded = false;
  #error;
  #wake = () => {};

  constructor(port, deadline) {
    this.#deadline = deadline;
    this.#socket = net.connect({ host: "127.0.0.1", port, noDelay: true });

    this.#socket.on("data", (chunk) => {
      this.#chunks.push(chunk);
      this.#size += chunk.length;

      if (this.#size > REPLY_LIMIT) {
        this.#fail(new WireError(`a reply has more than ${REPLY_LIMIT} bytes`));
      }

      this.#wake();
    });

    this.#socket.on("error", (error) => {
      if (!GONE.has(error.code)) {
        this.#error ??= new WireError(`the connection failed: ${error.message}`, { cause: error });
      }
    });

    for (const end of ["end", "close"]) {
      this.#socket.on(end, () => {
        this.#hasEnded = true;
        this.#wake();
      });
    }
  }

  /** A connection that has gone takes no bytes. What it answered tells why. */
  write(bytes) {
    if (!this.#socket.destroyed && !this.#socket.writableEnded) {
      this.#socket.write(bytes);
    }
  }

  close() {
    this.#socket.destroy();
  }

  /** Returns when the server asks for the body. By then it has accepted the request. */
  async continued() {
    const head = await this.#until("100 Continue", () => this.#takeHead());

    if (head?.status !== 100) {
      throw new WireError(`expected 100 Continue, got ${head?.status ?? "the end"}`);
    }
  }

  /** Reads one whole reply. Too few or too many bytes are an error. */
  async reply(method) {
    let head;

    for (let count = 0; !head || head.status < 200; count += 1) {
      head = await this.#until("a reply", () => this.#takeHead());

      if (!head) {
        throw new WireError(`the connection ended without a whole reply (${this.#size} bytes)`);
      }

      if (count > INTERIM_LIMIT) {
        throw new WireError("the server never gets to its reply");
      }
    }

    const length = this.#bodyLength(method, head);

    await this.#until("the rest of a reply", () => this.#size >= length || undefined);

    if (this.#size !== length) {
      throw new WireError(`a reply has ${this.#size} bytes and names ${length}`);
    }

    this.close();
    return { ...head, body: this.#all() };
  }

  /** Everything that arrives until the server ends the connection. It has to end it. */
  async rest() {
    await this.#until("the end of the connection", () => undefined);
    return this.#all();
  }

  #bodyLength(method, { status, headers }) {
    if (method === "HEAD" || status === 204 || status === 304) {
      return 0;
    }

    const text = headers.get("content-length") ?? "";

    if (headers.has("transfer-encoding") || !/^\d{1,9}$/.test(text)) {
      throw new WireError("this client needs a reply with a Content-Length");
    }

    if (Number(text) > REPLY_LIMIT) {
      throw new WireError(`a reply has more than ${REPLY_LIMIT} bytes`);
    }

    return Number(text);
  }

  #all() {
    const all = Buffer.concat(this.#chunks);
    this.#chunks = [all];
    return all;
  }

  #takeHead() {
    const all = this.#all();
    const end = all.indexOf("\r\n\r\n");

    if (end > HEAD_LIMIT || (end < 0 && all.length > HEAD_LIMIT)) {
      throw new WireError(`the head of a reply has more than ${HEAD_LIMIT} bytes`);
    }

    if (end < 0) {
      return undefined;
    }

    this.#chunks = [all.subarray(end + 4)];
    this.#size = all.length - end - 4;
    return parseHead(all.toString("latin1", 0, end));
  }

  #fail(error) {
    this.#error ??= error;
    this.#hasEnded = true;
    this.#socket.destroy();
    this.#wake();
  }

  /** Asks after each piece. Returns nothing when the connection ends first. */
  async #until(what, ask) {
    const timer = setTimeout(
      () => this.#fail(new WireError(`waited ${this.#deadline} ms for ${what}`)),
      this.#deadline,
    );

    try {
      for (;;) {
        if (this.#error) {
          throw this.#error;
        }

        const answer = ask();

        if (answer !== undefined || this.#hasEnded) {
          return answer;
        }

        await new Promise((wake) => {
          this.#wake = wake;
        });
      }
    } catch (error) {
      this.close();
      throw error;
    } finally {
      clearTimeout(timer);
    }
  }
}

/** The head of a request. Each request has a connection of its own. */
export const requestHead = (port, method, path, headers) => {
  const lines = Object.entries({ host: `127.0.0.1:${port}`, connection: "close", ...headers });
  const text = [`${method} ${path} HTTP/1.1`, ...lines.map(([name, value]) => `${name}: ${value}`)];

  if (text.some((line) => /[\r\n]/.test(line))) {
    throw new WireError("a request has a line break in its head");
  }

  return `${text.join("\r\n")}\r\n\r\n`;
};
