// Black-box harness for the emulator's HTTP contract. It needs only Node.
//
//   PUTEMU=/absolute/path/to/frozen-0.12.0/putemu node --test tests/contracts/*.test.mjs
//   PUTILATOR=/absolute/path/to/putilator node --test tests/contracts/*.test.mjs
//
// PUTILATOR also accepts the local putemu alias. PUTILATOR_VERSION overrides either default.
// Set exactly one binary. Nothing is searched on PATH, built or downloaded.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { accessSync, constants, mkdtempSync, rmSync, statSync } from 'node:fs'
import http from 'node:http'
import { tmpdir } from 'node:os'
import { isAbsolute, join } from 'node:path'

/** Long enough for a slow machine. Only a broken emulator needs all of it. */
export const DEADLINE = 10_000
const STOP_DEADLINE = 3_000
const REPLY_LIMIT = 16 * 1024 * 1024
const OUTPUT_LIMIT = 4 * 1024 * 1024

export const VIDEO = 1001
export const SET_POSITION = 'files.start-from.set'
export const CREATE_LINK = 'sharing.links.create'

function binary() {
  const chosen = ['PUTILATOR', 'PUTEMU'].filter((name) => process.env[name])
  if (chosen.length !== 1) {
    throw new Error('set exactly one of PUTILATOR or PUTEMU to the absolute path of the binary to test')
  }
  const path = process.env[chosen[0]]
  if (!isAbsolute(path)) throw new Error(`${chosen[0]} must be an absolute path`)
  if (!statSync(path).isFile()) throw new Error(`${chosen[0]} is not a file`)
  accessSync(path, constants.X_OK)
  return path
}

const running = new Map()

function cleanUp() {
  for (const [child, folder] of running) {
    child.kill('SIGKILL')
    rmSync(folder, { recursive: true, force: true })
  }
  running.clear()
}
process.once('exit', cleanUp)
for (const [signal, code] of [['SIGINT', 130], ['SIGTERM', 143]]) {
  process.once(signal, () => process.exit(code))
}

function within(promise, time, what) {
  let timer
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} took more than ${time} ms`)), time)
  })
  return Promise.race([promise, late]).finally(() => clearTimeout(timer))
}

/** Asks again until the answer is not undefined. */
export async function waitFor(what, ask) {
  const end = performance.now() + DEADLINE
  for (;;) {
    const answer = await ask()
    if (answer !== undefined) return answer
    if (performance.now() > end) throw new Error(`${what} never happened`)
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
}

export const bearer = (token) => ({ authorization: `Bearer ${token}` })
export const basic = (user, password) => ({
  authorization: `Basic ${Buffer.from(`${user}:${password}`).toString('base64')}`,
})

/** One emulated account, on its own port. */
export class World {
  constructor(started, emulator) {
    // A binary that names another host must not make this harness call it.
    assert.match(started.url, /^http:\/\/127\.0\.0\.1:\d+$/)
    assert.equal(typeof started.token, 'string')
    assert.equal(typeof started.secret, 'string')
    assert.ok(started.secret.length >= 32, 'the control secret is too short')
    this.url = started.url
    this.port = Number(new URL(started.url).port)
    this.token = started.token
    this.secret = started.secret
    this.video = started.video
    this.emulator = emulator
  }

  /** The path of a link in a reply. A link to another host is a failure. */
  path(link) {
    const url = new URL(link, this.url)
    assert.equal(url.origin, this.url, 'a reply links to another host')
    return url.pathname + url.search
  }

  /**
   * Begins a request without waiting for its reply. `node:http` never follows a redirect and
   * ignores proxies. With `late`, the body waits for `finish(body)`.
   */
  begin(method, path, { headers = {}, body, late } = {}) {
    assert.ok(path.startsWith('/'), 'only a path of this world')
    const sent = body === undefined || typeof body === 'string' ? body : JSON.stringify(body)
    const all = { ...headers }
    const length = late ?? (sent === undefined ? 0 : Buffer.byteLength(sent))
    if (length > 0 && !all['content-type']) all['content-type'] = 'application/json'
    if (length > 0 || method !== 'GET') all['content-length'] = length
    if (late !== undefined) all.expect = '100-continue'
    const request = http.request({
      host: '127.0.0.1', port: this.port, method, path, headers: all, agent: false,
    })
    const state = { settled: false, received: 0 }
    const reply = new Promise((resolve, reject) => {
      request.on('error', reject)
      request.on('response', (response) => {
        const chunks = []
        let size = 0
        response.on('error', reject)
        response.on('data', (chunk) => {
          size += chunk.length
          state.received = size
          if (size > REPLY_LIMIT) request.destroy(new Error('the reply is too large'))
          else chunks.push(chunk)
        })
        response.on('end', () => {
          const bytes = Buffer.concat(chunks)
          let json
          try {
            json = JSON.parse(bytes.toString())
          } catch {
            json = undefined
          }
          resolve({ status: response.statusCode, headers: response.headers, bytes, json })
        })
      })
    })
    const done = within(reply, DEADLINE, `${method} ${path.split('?')[0]}`).finally(() => {
      state.settled = true
      request.destroy()
    })
    // A test that fails before it reads the reply must not end the whole run.
    done.catch(() => {})
    const ready = late === undefined
      ? undefined
      : within(new Promise((resolve) => request.once('continue', resolve)), DEADLINE, '100 Continue')
    ready?.catch(() => {})
    if (late === undefined) request.end(sent)
    else request.flushHeaders()
    return {
      done,
      ready,
      finish: (text) => request.end(text),
      leave: () => request.destroy(),
      get settled() { return state.settled },
      get received() { return state.received },
    }
  }

  send(method, path, options) {
    return this.begin(method, path, options).done
  }

  get(path, token = this.token) {
    return this.send('GET', path, { headers: token === null ? {} : bearer(token) })
  }

  post(path, body, token = this.token) {
    return this.send('POST', path, { headers: token === null ? {} : bearer(token), body })
  }

  /** A control that has to work. */
  async control(method, name, body) {
    const reply = await this.send(method, `/_putemu/${name}`, { headers: bearer(this.secret), body })
    assert.equal(reply.status, 200, `${method} ${name}: ${reply.bytes}`)
    return reply.json
  }

  async world(options = {}) {
    return new World(await this.control('POST', 'world', options), this.emulator)
  }

  fault(operation, effect, more = {}) {
    return this.control('POST', 'fault', { operation, effect, ...more })
  }

  release(operation) {
    return this.control('POST', 'fault/release', { operation })
  }

  at(now) {
    return this.control('POST', 'clock', { now })
  }

  reset() {
    return this.control('POST', 'reset')
  }

  async faults() {
    return (await this.control('GET', 'fault')).faults
  }

  async log() {
    return (await this.control('GET', 'log')).requests
  }

  async records() {
    return (await this.control('GET', 'records')).requests
  }

  /** Returns when this many requests of the operation are held. */
  waiting(operation, count = 1) {
    return waitFor(`${count} held ${operation}`, async () => {
      const found = (await this.faults()).filter((fault) => fault.operation === operation)
      return found.reduce((sum, fault) => sum + fault.waiting, 0) === count ? true : undefined
    })
  }

  async position() {
    const reply = await this.get(`/v2/files/${VIDEO}/start-from`)
    assert.equal(reply.status, 200)
    return reply.json.start_from
  }

  beginPosition(time) {
    return this.begin('POST', `/v2/files/${VIDEO}/start-from/set`, {
      headers: bearer(this.token), body: { time },
    })
  }

  async links() {
    const reply = await this.get('/v2/public_share/list')
    assert.equal(reply.status, 200)
    return reply.json.public_shares
  }

  async share(file) {
    const reply = await this.send('POST', `/v2/public_share/${file}`, { headers: bearer(this.token) })
    assert.equal(reply.status, 200)
    return reply.json.public_share
  }

  revoke(link) {
    return this.send('DELETE', `/v2/public_share/${link.id}`, { headers: bearer(this.token) })
  }

  /** What the public contract says about a token. */
  async scope(token) {
    const reply = await this.get('/v2/oauth2/validate', token)
    assert.equal(reply.status, 200)
    return reply.json.result ? reply.json.token_scope : null
  }
}

/** Starts a binary of its own for one test, with a private home, and stops it afterwards. */
export async function start(t, args = []) {
  const path = binary()
  const folder = mkdtempSync(join(tmpdir(), 'putemu-contract-'))
  let child
  try {
    child = spawn(path, ['--json', '--port', '0', 'start', ...args], {
      cwd: folder,
      // Nothing else of the caller's environment, so no token, proxy or cache gets in.
      env: { HOME: folder, XDG_CACHE_HOME: join(folder, 'cache'), TMPDIR: folder },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
  } catch (error) {
    rmSync(folder, { recursive: true, force: true })
    throw error
  }
  running.set(child, folder)

  const emulator = { folder, stdout: '', stderr: '' }
  for (const name of ['stdout', 'stderr']) {
    child[name].setEncoding('utf8')
    child[name].on('data', (text) => {
      if (emulator[name].length + text.length > OUTPUT_LIMIT) child.kill('SIGKILL')
      else emulator[name] += text
    })
  }
  const ended = new Promise((resolve) => {
    child.once('error', (error) => resolve({ error }))
    child.once('exit', (code, signal) => resolve({ code, signal }))
  })
  let stopping
  emulator.stop = () => {
    stopping ??= (async () => {
      child.kill('SIGTERM')
      try {
        return await within(ended, STOP_DEADLINE, 'stopping')
      } catch (error) {
        child.kill('SIGKILL')
        await within(ended, STOP_DEADLINE, 'killing')
        throw error
      }
    })()
    return stopping
  }
  t.after(async () => {
    try {
      await emulator.stop()
    } finally {
      child.kill('SIGKILL')
      running.delete(child)
      rmSync(folder, { recursive: true, force: true })
    }
  })

  const first = await Promise.race([
    waitFor('the start line', () => (emulator.stdout.includes('\n') ? emulator.stdout.split('\n')[0] : undefined)),
    ended.then((end) => {
      throw new Error(`the binary ended before it started: ${end.error ?? end.signal ?? end.code}\n${emulator.stderr}`)
    }),
  ])
  return new World(JSON.parse(first), emulator)
}

export function refused(reply, status, type) {
  assert.equal(reply.status, status, String(reply.bytes))
  assert.equal(reply.json?.status, 'ERROR')
  assert.equal(reply.json.status_code, status)
  assert.equal(reply.json.error_type, type)
}
