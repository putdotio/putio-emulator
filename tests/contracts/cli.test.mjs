// The command line, worlds, records and visitors.

import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import {
  closeSync, constants, existsSync, mkdtempSync, openSync, readdirSync, readFileSync, readSync, rmSync, unlinkSync,
} from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { basename, isAbsolute, join } from 'node:path'
import { test } from 'node:test'

import { bearer, DEADLINE, start, VIDEO, waitFor, World } from './harness.mjs'

const COUNTER = readFileSync(new URL('../../assets/counter.mp4', import.meta.url))
const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
const TOKEN = 'oauth_token=putemu-token'
const SITE = { origin: 'https://example.com' }
/** The version that each binary under test prints. */
const VERSIONS = { PUTEMU: '0.12.0', PUTILATOR: '0.0.0' }

function binary() {
  const chosen = Object.keys(VERSIONS).filter((name) => process.env[name])
  assert.equal(chosen.length, 1, 'set exactly one of PUTILATOR or PUTEMU')
  const path = process.env[chosen[0]]
  assert.ok(isAbsolute(path), `${chosen[0]} must be an absolute path`)
  return { path, name: basename(path), version: process.env.PUTILATOR_VERSION ?? VERSIONS[chosen[0]] }
}

const utf8 = (bytes) => new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
const lines = (text) => text.split('\n').filter((line, at, all) => line !== '' || at < all.length - 1)
const environment = (folder, cache) => ({ HOME: folder, XDG_CACHE_HOME: cache, TMPDIR: folder })
const stateFile = (world) => join(world.emulator.folder, 'cache', 'putemu', `${world.port}.json`)

function within(promise, what) {
  let timer
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} took more than ${DEADLINE} ms`)), DEADLINE)
  })
  return Promise.race([promise, late]).finally(() => clearTimeout(timer))
}

function temporary(t) {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-contract-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  return folder
}

/** Runs one command to its end. `stdout` can be a file descriptor. */
async function command(folder, args, { cache = join(folder, 'cache'), stdout = 'pipe' } = {}) {
  const child = spawn(binary().path, args, {
    cwd: folder, env: environment(folder, cache), stdio: ['ignore', stdout, 'pipe'],
  })
  const read = { stdout: [], stderr: [] }
  for (const name of ['stdout', 'stderr']) child[name]?.on('data', (chunk) => read[name].push(chunk))
  const ended = new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('close', (code, signal) => resolve({ code, signal }))
  })
  try {
    const { code, signal } = await within(ended, args.join(' '))
    return { code, signal, stdout: utf8(Buffer.concat(read.stdout)), stderr: utf8(Buffer.concat(read.stderr)) }
  } finally {
    child.kill('SIGKILL')
  }
}

/** Runs a command against the port of a world. */
const run = (world, args) => command(world.emulator.folder, ['--json', '--port', String(world.port), ...args])

/** The log as the command prints it. */
async function log(world, args = []) {
  const output = await run(world, ['log', ...args])
  assert.equal(output.code, 0, output.stderr)
  return lines(output.stdout).map((line) => JSON.parse(line))
}

/** Asks a control that may refuse. */
const control = (world, method, name, body) =>
  world.send(method, `/_putemu/${name}`, { headers: bearer(world.secret), body })

/** Asks with only the token that the path has. */
const ask = (world, path) => world.get(path, null)

const watch = (world) => ask(world, world.path(world.video))

/** Keeps its connection, for a test that asks many times. A system has few ports. */
function steady(t, world) {
  const agent = new http.Agent({ keepAlive: true, maxSockets: 1 })
  t.after(() => agent.destroy())
  return (method, path, body) => within(new Promise((resolve, reject) => {
    const headers = body === undefined
      ? {}
      : { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) }
    const request = http.request({ host: '127.0.0.1', port: world.port, method, path, headers, agent })
    request.on('error', reject)
    request.on('response', (response) => {
      response.on('error', reject)
      response.on('end', () => resolve(response.statusCode))
      response.resume()
    })
    request.end(body)
  }), `${method} ${path.split('?')[0]}`)
}

/** A connection that a test writes and reads by hand. */
class Connection {
  bytes = Buffer.alloc(0)
  ended = false

  constructor(world) {
    this.socket = net.connect({ host: '127.0.0.1', port: world.port, noDelay: true })
    this.socket.on('data', (chunk) => { this.bytes = Buffer.concat([this.bytes, chunk]) })
    this.socket.on('end', () => { this.ended = true })
    this.socket.on('error', (error) => { this.error = error })
  }

  static async open(t, world, request) {
    const connection = new Connection(world)
    t.after(() => connection.socket.destroy())
    await waitFor('the connection', () => {
      if (connection.error) throw connection.error
      return connection.socket.pending ? undefined : true
    })
    if (request) connection.socket.write(request)
    return connection
  }

  async take(length) {
    await waitFor(`${length} bytes`, () => {
      if (this.bytes.length >= length) return true
      if (this.ended || this.error) throw new Error('the connection ended early', { cause: this.error })
      return undefined
    })
    const taken = this.bytes.subarray(0, length)
    this.bytes = this.bytes.subarray(length)
    return taken
  }

  async head() {
    const end = await waitFor('the head of the reply', () => {
      const at = this.bytes.indexOf('\r\n\r\n')
      if (at >= 0) return at + 4
      if (this.ended || this.error) throw new Error('the connection ended early', { cause: this.error })
      return undefined
    })
    return utf8(await this.take(end))
  }

  /** Reads until the emulator ends the connection. A silent connection is a failure. */
  async rest() {
    await waitFor('the end of the connection', () => (this.ended || this.error ? true : undefined))
    if (this.error) assert.equal(this.error.code, 'ECONNRESET')
    return utf8(this.bytes)
  }

  /** Reads a whole reply. Here a reset is a failure too. */
  async reply() {
    const text = await this.rest()
    assert.equal(this.error, undefined)
    return text
  }

  async status() {
    return Number((await this.reply()).split(' ')[1])
  }
}

/** Sends a write without its body. Returns when the emulator waits for the rest. */
async function begin(t, world, path, token, length) {
  const connection = await Connection.open(t, world,
    `POST ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\n`
    + `Authorization: Bearer ${token}\r\nContent-Type: application/json\r\n`
    + `Content-Length: ${length}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n`)
  assert.equal(utf8(await connection.take(25)), 'HTTP/1.1 100 Continue\r\n\r\n')
  return connection
}

/** Opens the video and reads the head of the reply. */
async function openVideo(t, world) {
  const connection = await Connection.open(t, world,
    `GET ${world.path(world.video)} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
  const head = (await connection.head()).toLowerCase()
  assert.ok(head.includes(`content-length: ${COUNTER.length}\r\n`), head)
  return connection
}

/** Fails when something still uses the port. */
async function bind(world) {
  const server = net.createServer()
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen({ host: '127.0.0.1', port: world.port, exclusive: true }, resolve)
  })
  await new Promise((resolve) => server.close(resolve))
}

/** A real pipe. Node gives a child a socket, which holds more and can end in another way. */
function pipe(folder) {
  const path = join(folder, 'pipe')
  execFileSync('mkfifo', [path])
  try {
    const reader = openSync(path, constants.O_RDONLY | constants.O_NONBLOCK)
    return { reader, writer: openSync(path, constants.O_WRONLY) }
  } finally {
    unlinkSync(path)
  }
}

/** Runs a command whose output has no reader. It has to end well and say nothing. */
async function runUnread(folder, args, cache) {
  const { reader, writer } = pipe(folder)
  closeSync(reader)
  let output
  try {
    output = await command(folder, args, { cache, stdout: writer })
  } finally {
    closeSync(writer)
  }
  assert.deepEqual([output.code, output.stderr], [0, ''], args.join(' '))
}

/** Starts an emulator and reads only the first line. `leave` closes the pipe. */
async function startUnread(t) {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-contract-'))
  const { reader, writer } = pipe(folder)
  let child
  try {
    child = spawn(binary().path, ['--json', '--port', '0', 'start'], {
      cwd: folder, env: environment(folder, join(folder, 'cache')), stdio: ['ignore', writer, 'pipe'],
    })
  } finally {
    closeSync(writer)
  }
  let open = true
  const leave = () => {
    if (open) closeSync(reader)
    open = false
  }
  const state = { stderr: '', end: undefined }
  child.stderr.setEncoding('utf8').on('data', (text) => { state.stderr += text })
  const ended = new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('close', (code, signal) => {
      state.end = { code, signal }
      resolve(state.end)
    })
  })
  ended.catch(() => {})
  const kill = () => child.kill('SIGKILL')
  process.once('exit', kill)
  t.after(async () => {
    kill()
    await ended.catch(() => {})
    process.off('exit', kill)
    leave()
    rmSync(folder, { recursive: true, force: true })
  })

  let line = ''
  const byte = Buffer.alloc(1)
  await waitFor('the start line', () => {
    for (;;) {
      let count
      try {
        count = readSync(reader, byte, 0, 1, null)
      } catch (error) {
        if (error.code === 'EAGAIN') return undefined
        throw error
      }
      if (count === 0) throw new Error(`the binary ended before it started: ${state.stderr}`)
      if (byte[0] === 10) return true
      line += byte.toString('latin1')
    }
  })
  const world = new World(JSON.parse(line), { folder })
  const stop = () => {
    child.kill('SIGTERM')
    return within(ended, 'stopping')
  }
  return { world, state, leave, stop }
}

test('cli::prints_its_version', async (t) => {
  const { name, version } = binary()
  assert.ok(['putemu', 'putilator'].includes(name), name)
  const output = await command(temporary(t), ['--version'])
  assert.equal(output.code, 0)
  assert.equal(output.stdout, `${name} ${version}\n`)
})

test('cli::starts_with_a_link_to_a_video', async (t) => {
  const world = await start(t)
  const reply = await watch(world)
  assert.equal(reply.status, 200)
  assert.equal(reply.headers['content-type'], 'video/mp4')
  assert.ok(reply.bytes.equals(COUNTER))
})

test('cli::says_when_nothing_runs_on_the_port', async (t) => {
  const output = await command(temporary(t), ['--port', '1', 'approve', 'ABCDEF'])
  assert.equal(output.code, 1)
  assert.ok(output.stderr.includes('not running on port 1'), output.stderr)
})

async function assertDeviceCanBrowse(world, check) {
  const checked = await ask(world, check)
  assert.equal(checked.status, 200)
  assert.equal(typeof checked.json.oauth_token, 'string')
  const list = await ask(world, `/v2/files/list?oauth_token=${checked.json.oauth_token}`)
  assert.deepEqual([list.status, list.json.files[0].name], [200, 'Films'])
}

test('cli::a_device_signs_in_after_approval', async (t) => {
  const world = await start(t)
  const reply = await ask(world, '/v2/oauth2/oob/code?app_id=1&client_name=TV')
  assert.equal(reply.status, 200)
  const { code } = reply.json
  assert.equal(typeof code, 'string')
  const check = `/v2/oauth2/oob/code/${code}`
  const before = await ask(world, check)
  assert.equal(before.status, 200)
  assert.deepEqual(before.json, { oauth_token: null, status: 'OK' })

  assert.notEqual((await run(world, ['approve', 'WRONG'])).code, 0)
  assert.equal((await run(world, ['approve', code.toLowerCase()])).code, 0)

  await assertDeviceCanBrowse(world, check)
})

test('cli::can_approve_every_device_by_itself', async (t) => {
  const world = await start(t, ['--approve-codes'])
  const { code } = (await ask(world, '/v2/oauth2/oob/code?app_id=1')).json
  assert.equal(typeof code, 'string')
  await assertDeviceCanBrowse(world, `/v2/oauth2/oob/code/${code}`)
})

test('cli::reports_what_it_does_not_know', async (t) => {
  const world = await start(t)
  const error = await ask(world, `/v2/zips/list?${TOKEN}`)
  assert.deepEqual([error.status, error.json.error_type], [501, 'PUTEMU_UNKNOWN_REQUEST'])
  assert.ok(error.json.error_message.includes('GET /v2/zips/list'))
  assert.equal((await ask(world, `/v2/files/list?${TOKEN}`)).status, 200)
  assert.equal((await ask(world, `/v2/files/list?${TOKEN}&invisible=1`)).status, 200)

  const unknown = await log(world, ['--unknown'])
  assert.equal(unknown.length, 2)
  assert.equal(unknown[0].path, '/v2/zips/list')
  assert.deepEqual(unknown[1].unknown_options, ['invisible'])
  const all = await log(world)
  assert.equal(all.length, 3)
  assert.ok(!JSON.stringify(all).includes('putemu-token'))
})

test('cli::controls_need_the_secret_and_refuse_web_pages', async (t) => {
  const world = await start(t)
  assert.equal((await ask(world, '/_putemu/log')).status, 403)
  const secret = bearer(world.secret)
  const status = async (headers) => (await world.send('GET', '/_putemu/log', { headers })).status
  assert.equal(await status(secret), 200)
  assert.equal(await status({ ...secret, ...SITE }), 403)
})

test('cli::changes_a_config_value_with_put_and_delete', async (t) => {
  const world = await start(t)
  const config = async () => {
    const reply = await ask(world, `/v2/config?${TOKEN}`)
    assert.equal(reply.status, 200)
    return reply.json.config.autoplay_next_video ?? null
  }
  const path = `/v2/config/autoplay_next_video?${TOKEN}`
  assert.equal(await config(), true)
  assert.equal((await world.send('PUT', path, { body: '{"value":{"on":false}}' })).status, 200)
  assert.deepEqual(await config(), { on: false })
  assert.equal((await world.send('DELETE', path)).status, 200)
  assert.equal(await config(), null)

  const error = await world.send('PATCH', path)
  assert.equal(error.status, 501)
  assert.ok(error.json.error_message.includes('PATCH'))
  assert.equal((await log(world, ['--unknown'])).length, 1)
})

test('cli::lists_the_options_of_the_address_and_the_form', async (t) => {
  const output = await command(temporary(t), ['--json', 'operations'])
  const operation = lines(output.stdout)
    .map((line) => JSON.parse(line))
    .find(({ name }) => name === 'files.list.continue')
  assert.ok(operation)
  assert.deepEqual(operation.query, { per_page: 'number' })
  assert.deepEqual(operation.form, { cursor: 'text', per_page: 'number' })
})

test('cli::reports_a_body_that_it_does_not_read', async (t) => {
  const world = await start(t)
  const path = `/v2/config/theme?${TOKEN}`
  const send = (kind, body) => world.send('PUT', path, { headers: { 'content-type': kind }, body })
  const error = await send('text/plain', 'dark')
  assert.deepEqual([error.status, error.json.error_type], [501, 'PUTEMU_UNKNOWN_REQUEST'])
  assert.equal((await send('application/json', '[]')).status, 400)
  const large = ' '.repeat(1024 * 1024 + 1)
  assert.equal((await send('application/json', large)).status, 413)
  assert.equal((await world.send('PUT', `${path}&hidden=1`, { body: large })).status, 413)

  const all = await log(world)
  assert.deepEqual(all.map(({ operation, status, unknown }) => [operation, status, unknown]), [
    ['config.set', 501, true],
    ['config.set', 400, false],
    ['config.set', 413, false],
    ['config.set', 413, true],
  ])
  assert.deepEqual(all[3].unknown_options, ['hidden'])
  assert.deepEqual(await log(world, ['--unknown']), [all[0], all[3]])
})

test('cli::a_start_that_nobody_reads_leaves_nothing_behind', async (t) => {
  const folder = temporary(t)
  const cache = join(folder, 'unread')
  await runUnread(folder, ['--port', '0', 'start'], cache)
  assert.deepEqual(readdirSync(join(cache, 'putemu')), [])
})

test('cli::every_command_ends_quietly_when_nobody_reads_its_output', async (t) => {
  const world = await start(t)
  await world.get('/v2/files/list')
  const { code } = (await ask(world, '/v2/oauth2/oob/code?app_id=1')).json
  assert.equal(typeof code, 'string')
  const commands = [
    [0, 'start'],
    [world.port, '--help'],
    [world.port, 'operations'],
    [world.port, 'log'],
    [world.port, 'world'],
    [world.port, 'approve', code],
    [world.port, 'fault', 'files.list', 'status=503'],
    [world.port, 'expire-links'],
    [world.port, 'reset'],
    [world.port, 'close'],
  ]
  for (const [port, ...args] of commands) {
    for (const json of [[], ['--json']]) {
      const other = await world.world()
      const chosen = args[0] === 'close' ? other.port : port
      await runUnread(world.emulator.folder, ['--port', String(chosen), ...json, ...args])
    }
  }
})

test('cli::start_answers_and_ends_when_its_reader_leaves', async (t) => {
  const { world, state, leave } = await startUnread(t)
  leave()
  const list = `/v2/files/list?${TOKEN}`
  assert.equal((await ask(world, list)).status, 200)
  const end = await waitFor('the end of the emulator', async () => {
    await ask(world, list).catch(() => {})
    return state.end
  })
  assert.deepEqual([end.code, state.stderr], [0, ''])
})

test('cli::answers_when_nobody_reads_its_output', async (t) => {
  const { world, leave, stop } = await startUnread(t)
  const send = steady(t, world)
  for (let count = 0; count < 1500; count += 1) assert.equal(await send('GET', '/v2/config'), 401)
  assert.equal((await stop()).code, 0)
  leave()
})

test('worlds::a_world_has_its_own_address_token_and_data', async (t) => {
  const first = await start(t)
  const one = await first.world({})
  const two = await first.world({ approve_codes: true })
  const tokens = [first.token, one.token, two.token]
  assert.equal(new Set(tokens).size, 3)
  for (const world of [first, one, two]) {
    for (const token of tokens) {
      const { status } = await ask(world, `/v2/files/list?oauth_token=${token}`)
      assert.equal(status, token === world.token ? 200 : 401, token)
    }
    assert.equal((await watch(world)).status, 200)
  }

  const theme = async (world) => {
    const reply = await world.get('/v2/config')
    assert.equal(reply.status, 200)
    return reply.json.config.theme ?? null
  }
  await one.send('PUT', `/v2/config/theme?oauth_token=${one.token}`, { body: '{"value":"dark"}' })
  assert.equal(await theme(one), 'dark')
  assert.equal(await theme(two), null)
  assert.equal(await theme(first), null)
})

test('worlds::a_code_works_only_in_its_own_world', async (t) => {
  const first = await start(t)
  const one = await first.world({})
  const auto = await first.world({ approve_codes: true })
  const signIn = async (world) => {
    const { code } = (await ask(world, '/v2/oauth2/oob/code?app_id=1')).json
    assert.equal(typeof code, 'string')
    return code
  }
  const token = async (world, code) =>
    (await ask(world, `/v2/oauth2/oob/code/${code}`)).json?.oauth_token ?? null
  const code = await signIn(one)
  assert.notEqual(await signIn(first), code)
  assert.notEqual((await run(first, ['approve', code])).code, 0)
  assert.equal(await token(one, code), null)
  assert.equal((await run(one, ['approve', code])).code, 0)
  assert.equal(typeof await token(one, code), 'string')
  assert.equal(typeof await token(auto, await signIn(auto)), 'string')
})

test('worlds::a_fault_and_the_log_stay_in_their_world', async (t) => {
  const first = await start(t)
  const one = await first.world({})
  const two = await first.world({})
  await one.fault('files.list', { status: 503 })
  const list = async (world) => (await world.get('/v2/files/list')).status
  assert.deepEqual([await list(one), await list(two), await list(two)], [503, 200, 200])
  assert.deepEqual([(await log(one)).length, (await log(two)).length], [1, 2])
  assert.equal((await log(first)).length, 0)
})

test('worlds::the_command_makes_a_world', async (t) => {
  const first = await start(t)
  const output = await run(first, ['world'])
  assert.equal(output.code, 0, output.stderr)
  const made = new World(JSON.parse(output.stdout), first.emulator)
  assert.equal((await ask(made, `/v2/files/list?oauth_token=${made.token}`)).status, 200)
  assert.notEqual(made.url, first.url)

  const error = await control(first, 'POST', 'world', { files: 1 })
  assert.equal(error.status, 400)
  assert.ok(error.json.error.includes('files'))
})

test('worlds::a_closed_world_leaves_nothing_behind', async (t) => {
  const first = await start(t)
  const stay = await first.world({})
  for (const byCommand of [false, true]) {
    const world = await first.world({})
    await world.fault('media.content', { stall_after: 1000 })
    await world.fault('files.list', 'hold')
    const video = await openVideo(t, world)
    await video.take(1000)
    const begun = await begin(t, world, `/v2/files/${VIDEO}/start-from/set`, world.token, 11)
    const idle = await Connection.open(t, world)
    const held = await Connection.open(t, world,
      `GET /v2/files/list?oauth_token=${world.token} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n`)
    await waitFor('the held list', async () => ((await world.faults())[1].waiting === 1 ? true : undefined))

    if (byCommand) assert.equal((await run(world, ['close'])).code, 0)
    else assert.equal((await control(world, 'POST', 'close')).status, 200)
    assert.ok(!existsSync(stateFile(world)))
    await bind(world)
    assert.equal(await video.rest(), '')
    assert.deepEqual([await begun.status(), await held.status()], [503, 503])
    assert.equal(await idle.rest(), '')
    assert.notEqual((await run(world, ['reset'])).code, 0)
  }

  for (const world of [first, stay]) {
    assert.ok(existsSync(stateFile(world)))
    assert.equal((await watch(world)).status, 200)
  }
  const error = await control(first, 'POST', 'close')
  assert.equal(error.status, 400, String(error.bytes))
  assert.notEqual((await run(first, ['close'])).code, 0)
  assert.equal((await watch(first)).status, 200)
})

test('worlds::a_close_that_began_before_a_reset_closes_nothing', async (t) => {
  const first = await start(t)
  const world = await first.world({})
  const late = await begin(t, world, '/_putemu/close', world.secret, 2)
  await world.reset()
  late.socket.write('{}')
  assert.equal(await late.status(), 400)
  assert.equal((await watch(world)).status, 200)
})

test('worlds::a_port_is_free_as_soon_as_its_world_closes', async (t) => {
  const first = await start(t)
  for (let count = 0; count < 300; count += 1) {
    const world = await first.world({})
    assert.equal((await control(world, 'POST', 'close')).status, 200)
    await bind(world)
    assert.ok(!existsSync(stateFile(world)))
  }
})

test('worlds::stopping_ends_every_world_and_leaves_no_file', async (t) => {
  const first = await start(t)
  const one = await first.world({})
  const files = [stateFile(first), stateFile(one)]
  assert.deepEqual(files.map((file) => existsSync(file)), [true, true])
  unlinkSync(files[0])
  assert.equal((await first.emulator.stop()).code, 0)
  assert.deepEqual(files.map((file) => existsSync(file)), [false, false])
  await assert.rejects(watch(one), { code: 'ECONNREFUSED' })
})

test('records::a_world_records_only_when_a_test_asks', async (t) => {
  const first = await start(t)
  const error = await control(first, 'GET', 'records')
  assert.equal(error.status, 400)
  assert.ok(error.json.error.includes('--record'))

  const world = await first.world({ record: true })
  await world.send('POST', `/v2/files/${VIDEO}/start-from/set?source=tv`, {
    headers: { ...bearer(world.token), ...FORM },
    body: 'time=30&note=a%20b&raw={%20%22b%22:1.0,%22a%22:[]%20}',
  })
  await world.send('PUT', '/v2/nothing', { body: '{"value":{"on":true}}' })
  assert.deepEqual(await world.records(), [
    {
      method: 'POST',
      path: '/v2/files/1001/start-from/set',
      query: { source: 'tv' },
      form: { time: '30', note: 'a b', raw: '{ "b":1.0,"a":[] }' },
      json: null,
      body_missing: null,
      authorization: `Bearer ${world.token}`,
    },
    {
      method: 'PUT',
      path: '/v2/nothing',
      query: {},
      form: { value: '{"on":true}' },
      json: { value: { on: true } },
      body_missing: null,
      authorization: null,
    },
  ])

  assert.equal((await ask(world, '/_putemu/records')).status, 403)
  const text = JSON.stringify(await log(world))
  assert.ok(!text.includes(world.token) && !text.includes('a b'), text)

  await world.reset()
  assert.deepEqual(await world.records(), [])
  await ask(world, '/v2/nothing')
  assert.equal((await world.records()).length, 1)
})

test('records::a_token_from_elsewhere_stays_secret', async (t) => {
  const world = await start(t, ['--record'])
  const secret = 'a-real-token'
  for (const authorization of [
    'Bearer a-real-token',
    'token a-real-token',
    'Basic a-real-token',
    'a-real-token',
    'a-real-token x',
    'Bearer  a-real-token',
  ]) {
    await world.send('GET', `/v2/files/list?oauth_token=${secret}`, { headers: { authorization } })
  }
  // The names are in order, so the text of the value does not depend on who sorts it.
  await world.send('POST', '/v2/files/list', {
    body: {
      access_token: [secret],
      oauth_token: secret,
      text: JSON.stringify({ oauth_token: secret }),
      value: [{ access_token: 'putemu-token', oauth_token: secret }],
    },
  })
  await world.send('POST', '/v2/files/list', {
    headers: FORM, body: `oauth_token=${secret}&access_token=putemu-token`,
  })
  await ask(world, `/v2/public_share?id=${secret}`)

  const records = await world.records()
  assert.ok(!JSON.stringify(records).includes(secret), JSON.stringify(records))
  assert.deepEqual(records.slice(0, 6).map(({ authorization }) => authorization), [
    'Bearer unknown', 'token unknown', 'Basic unknown', 'unknown', 'unknown', 'Bearer unknown',
  ])
  assert.equal(records[0].query.oauth_token, 'unknown')
  assert.equal(records[8].query.id, 'unknown')
  const known = { access_token: 'putemu-token', oauth_token: 'unknown' }
  assert.deepEqual(records[7].form, known)
  assert.deepEqual(records[6].json.value, [known])
  assert.equal(records[6].form.value, JSON.stringify([known]))
})

test('records::a_record_shows_which_link_a_client_used', async (t) => {
  const world = await start(t, ['--record'])
  await control(world, 'POST', 'links/expire')
  assert.equal((await watch(world)).status, 401)
  const info = await ask(world, `/v2/account/info?download_token=1&oauth_token=${world.token}`)
  const fresh = info.json.info.download_token
  assert.equal(typeof fresh, 'string')
  await ask(world, `/v2/files/${VIDEO}/stream?oauth_token=${fresh}`)
  const records = await world.records()
  assert.equal(records[0].query.oauth_token, 'putemu-download-token')
  assert.equal(records[2].query.oauth_token, fresh)
})

test('records::a_record_says_why_its_body_is_missing', async (t) => {
  const world = await start(t, ['--record'])
  const large = `time=${'9'.repeat(1024 * 1024)}`
  const many = Array.from({ length: 300 }, (_, at) => `${at}=1&`).join('')
  const form = FORM['content-type']
  for (const [kind, body, status, reason] of [
    [form, large, 413, 'more than 1048576 bytes'],
    ['application/json', '[]', 400, 'not a JSON object'],
    ['text/plain', 'x', 501, 'text/plain'],
    [form, many, 413, undefined],
  ]) {
    const reply = await world.send('POST', `/v2/files/${VIDEO}/start-from/set?source=tv`, {
      headers: { ...bearer('real'), 'content-type': kind }, body,
    })
    assert.equal(reply.status, status)
    const record = (await world.records()).at(-1)
    assert.equal(record.method, 'POST')
    assert.equal(record.path, '/v2/files/1001/start-from/set')
    assert.deepEqual(record.query, { source: 'tv' })
    assert.equal(record.authorization, 'Bearer unknown')
    if (reason) assert.ok(record.body_missing.includes(reason), record.body_missing)
    else assert.equal(record.form['299'], '1')
  }
  assert.equal((await world.records()).length, 4)
})

test('records::records_have_a_limit', async (t) => {
  const world = await start(t, ['--record'])
  const body = `time=${'9'.repeat(900_000)}`
  for (let count = 0; count < 12; count += 1) {
    await world.send('POST', `/v2/files/${VIDEO}/start-from/set`, { headers: FORM, body })
  }
  const records = await world.control('GET', 'records')
  const kept = records.requests.length
  assert.equal(records.dropped, 12 - kept)
  assert.ok(kept >= 5 && kept < 12, String(kept))
})

async function position(world) {
  return (await ask(world, `/v2/files/${VIDEO}/start-from?${TOKEN}`)).json.start_from
}

test('visitors::another_website_changes_nothing_and_leaves_no_trace', async (t) => {
  const world = await start(t)
  const set = `/v2/files/${VIDEO}/start-from/set?${TOKEN}`
  const page = { origin: 'http://localhost:5173' }
  assert.equal((await world.send('POST', set, { headers: { ...FORM, ...page }, body: 'time=30' })).status, 200)
  assert.equal((await world.send('POST', set, { headers: FORM, body: 'time=31' })).status, 200)

  const clear = `/v2/files/${VIDEO}/start-from/delete?${TOKEN}`
  for (const [method, path, headers, body] of [
    ['POST', set, { ...FORM, ...SITE }, 'time=5'],
    ['POST', set, { ...FORM, origin: 'null' }, 'time=5'],
    ['GET', clear, { 'sec-fetch-site': 'cross-site' }],
    ['GET', clear, { referer: 'https://example.com/' }],
    ['GET', clear, { host: 'example.com' }],
    ['OPTIONS', set, SITE],
    ['GET', '/v2/nothing', SITE],
  ]) {
    const reply = await world.send(method, path, { headers, body })
    const why = `${method} ${JSON.stringify(headers)}`
    assert.equal(reply.json?.error_type, 'PUTEMU_FOREIGN_REQUEST', why)
    assert.equal(reply.status, 403, why)
  }

  assert.equal(await position(world), 31)
  assert.equal((await log(world)).length, 3)
})

test('visitors::another_website_gets_no_permission_to_read', async (t) => {
  const world = await start(t)
  for (const [origin, expected] of [['https://example.com', false], ['http://127.0.0.1:1', true]]) {
    const connection = await Connection.open(t, world,
      `GET /v2/files/list?${TOKEN} HTTP/1.1\r\nHost: localhost\r\nOrigin: ${origin}\r\n`
      + 'Connection: close\r\n\r\n')
    const reply = await connection.reply()
    assert.match(reply, /^HTTP\/1\.1 /)
    assert.equal(reply.toLowerCase().includes('access-control-allow-origin'), expected, reply)
  }
})

test('visitors::large_requests_leave_a_small_log', async (t) => {
  const world = await start(t)
  const set = `/v2/files/${VIDEO}/start-from/set?${TOKEN}`
  const name = 'n'.repeat(1_000_000)
  const names = Array.from({ length: 100_000 }, (_, number) => `n${number}&`).join('')
  for (const body of [name, names]) {
    for (let count = 0; count < 10; count += 1) {
      assert.equal((await world.send('POST', set, { headers: FORM, body })).status, 413)
    }
  }
  assert.equal((await ask(world, `/v2/${'p'.repeat(10_000)}`)).status, 501)
  const options = Array.from({ length: 150 }, (_, number) => `&n${number}=1`).join('')
  assert.equal((await ask(world, `/v2/files/list?${TOKEN}${options}`)).status, 200)
  assert.equal((await ask(world, `/v2/files/list?${TOKEN}&x=${'x'.repeat(17_000)}`)).status, 413)
  assert.equal(await position(world), 0)

  const all = await log(world)
  assert.equal(all.length, 24)
  const size = Buffer.byteLength(JSON.stringify(all))
  assert.ok(size < 12_000, String(size))
  assert.equal(all[21].unknown_options[20], 'and 130 more')
})

test('visitors::a_config_has_an_end', async (t) => {
  const world = await start(t)
  const send = steady(t, world)
  const set = (key, value) => send('PUT', `/v2/config/${key}?${TOKEN}`, JSON.stringify({ value }))
  assert.equal(await set('large', 'x'.repeat(100_000)), 413)
  let last
  for (let number = 0; number < 2_000 && last === undefined; number += 1) {
    if (await set(`k${number}`, 'x') !== 200) last = number
  }
  assert.equal(last, 1110)
  assert.equal(await set('k1', 'y'), 200)
})

test('visitors::a_request_cannot_write_to_the_terminal', async (t) => {
  const world = await start(t)
  const fake = 'x%0A200%20GET%20%20files.list%1B%5B2J%C2%9B2J'
  assert.equal((await ask(world, `/v2/files/list?${TOKEN}&${fake}=1`)).status, 200)
  for (const json of [['--json'], []]) {
    const { stdout } = await command(world.emulator.folder, [...json, '--port', String(world.port), 'log'])
    assert.equal(lines(stdout).length, 1, stdout)
    assert.doesNotMatch(stdout.trimEnd(), /\p{Cc}/u)
  }
})
