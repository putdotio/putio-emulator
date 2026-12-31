import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import net from 'node:net'
import { join } from 'node:path'
import { test } from 'node:test'

import { bearer, DEADLINE, start as startWorld, waitFor } from './harness.mjs'

const VIDEO = readFileSync(new URL('../../assets/counter.mp4', import.meta.url))
const LIST = '/v2/files/list?oauth_token=putemu-token'
const POSITION = '/v2/files/1001/start-from?oauth_token=putemu-token'
const SET_POSITION = '/v2/files/1001/start-from/set?oauth_token=putemu-token'
const CONTINUE = 'HTTP/1.1 100 Continue\r\n\r\n'

/** A raw connection. It tells a clean end, a reset and a silent connection apart. */
class Stream {
  #socket
  #bytes = Buffer.alloc(0)
  #ended = false
  #error
  #wake = () => {}

  constructor(port, request) {
    this.#socket = net.connect({ host: '127.0.0.1', port, noDelay: true })
    this.#socket.on('data', (chunk) => {
      this.#bytes = Buffer.concat([this.#bytes, chunk])
      this.#wake()
    })
    this.#socket.on('error', (error) => {
      this.#error = error
      this.#wake()
    })
    for (const name of ['end', 'close']) {
      this.#socket.on(name, () => {
        this.#ended = true
        this.#wake()
      })
    }
    this.#socket.write(request)
  }

  write(bytes) {
    this.#socket.write(bytes)
  }

  close() {
    this.#socket.destroy()
  }

  /** Waits for the next piece or the end. Returns false when nothing comes in time. */
  #next(time) {
    return new Promise((resolve) => {
      const timer = setTimeout(() => resolve(false), time)
      this.#wake = () => {
        clearTimeout(timer)
        resolve(true)
      }
    })
  }

  #take(length) {
    const taken = this.#bytes.subarray(0, length)
    this.#bytes = this.#bytes.subarray(length)
    return taken
  }

  async exact(length) {
    while (this.#bytes.length < length) {
      if (this.#error) throw this.#error
      assert.ok(!this.#ended, `the connection ended after ${this.#bytes.length} of ${length} bytes`)
      assert.ok(await this.#next(DEADLINE), 'the connection is silent')
    }
    return this.#take(length)
  }

  async head() {
    let end
    while ((end = this.#bytes.indexOf('\r\n\r\n')) < 0) {
      if (this.#error) throw this.#error
      assert.ok(!this.#ended, 'the connection ended in the head')
      assert.ok(await this.#next(DEADLINE), 'the connection is silent')
    }
    return this.#take(end + 4).toString()
  }

  /** Reads until the emulator ends the connection. Only with `reset` may it break it off. */
  async rest({ reset = false } = {}) {
    while (!this.#ended && !this.#error) {
      assert.ok(await this.#next(DEADLINE), 'the connection stays open')
    }
    if (this.#error && !(reset && this.#error.code === 'ECONNRESET')) throw this.#error
    return this.#take(this.#bytes.length)
  }

  /** Fails when a byte or the end comes within this time. */
  async silent(time) {
    const isQuiet = () => this.#bytes.length === 0 && !this.#ended && !this.#error
    assert.ok(isQuiet(), 'more came than expected')
    assert.equal(await this.#next(time), false, 'the connection is not silent')
    assert.ok(isQuiet())
  }

  /** Reads a reply to its end and returns its status. */
  async status() {
    return Number((await this.rest()).toString().split(' ')[1])
  }
}

const streams = new WeakMap()

async function start(t, args) {
  const opened = new Set()
  // Before the harness stops the emulator, so no open connection keeps it.
  t.after(() => {
    for (const stream of opened) stream.close()
  })
  const world = await startWorld(t, args)
  streams.set(world.emulator, opened)
  return world
}

function open(world, request) {
  const stream = new Stream(world.port, request)
  streams.get(world.emulator).add(stream)
  return stream
}

async function openVideo(world) {
  const stream = open(world, `GET ${world.path(world.video)} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
  const head = (await stream.head()).toLowerCase()
  assert.ok(head.includes(`content-length: ${VIDEO.length}\r\n`), head)
  return stream
}

/** Reads the whole video and leaves. */
async function wholeVideo(world) {
  const stream = await openVideo(world)
  const bytes = await stream.exact(VIDEO.length)
  stream.close()
  return bytes
}

/** What arrives of the video until the connection ends in any way. */
const videoUntilEnd = async (world) => (await openVideo(world)).rest({ reset: true })

/** The headers of a video reply, without its bytes. */
async function head(world) {
  const path = world.path(world.video)
  const stream = open(world, `HEAD ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n`)
  return (await stream.rest()).toString()
}

/** Sends a control without its body. Returns when the emulator waits for the rest. */
async function beginControl(world, name, length, method = 'POST') {
  const stream = open(world, [
    `${method} /_putemu/${name} HTTP/1.1`,
    'Host: 127.0.0.1',
    `Authorization: Bearer ${world.secret}`,
    'Content-Type: application/json',
    `Content-Length: ${length}`,
    'Expect: 100-continue',
    'Connection: close',
    '\r\n',
  ].join('\r\n'))
  assert.equal((await stream.exact(CONTINUE.length)).toString(), CONTINUE)
  return stream
}

/** Runs a command against the emulator of this world. */
async function run(world, args) {
  const { folder } = world.emulator
  const child = spawn(process.env.PUTILATOR || process.env.PUTEMU, ['--json', '--port', String(world.port), ...args], {
    cwd: folder,
    env: { HOME: folder, XDG_CACHE_HOME: join(folder, 'cache'), TMPDIR: folder },
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: DEADLINE,
  })
  const output = { stdout: '', stderr: '' }
  for (const name of ['stdout', 'stderr']) {
    child[name].setEncoding('utf8')
    child[name].on('data', (text) => { output[name] += text })
  }
  return new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('close', (code, signal) => resolve({ ...output, code, signal }))
  })
}

async function works(world, args) {
  const output = await run(world, args)
  assert.equal(output.code, 0, JSON.stringify(output))
}

/** The log as the command prints it. */
async function log(world) {
  const output = await run(world, ['log'])
  assert.equal(output.code, 0, JSON.stringify(output))
  return output.stdout.split('\n').filter(Boolean).map((line) => JSON.parse(line))
}

/** Asks without a token of its own. */
const get = (world, path) => world.send('GET', path)
const statusOf = async (world, path) => (await get(world, path)).status
const read = (world, path) =>
  get(world, `${path}${path.includes('?') ? '&' : '?'}oauth_token=${world.token}`)

/** A control that may fail. */
const control = (world, method, name, body) =>
  world.send(method, `/_putemu/${name}`, { headers: bearer(world.secret), body })

const setFault = (world, fault) => world.control('POST', 'fault', fault)
const videoFault = (world, effect, more = {}) =>
  setFault(world, { operation: 'media.content', effect, ...more })

/** Returns when the first fault has this value: how many wait, or how often it acted. */
const waitForFault = (world, name, value) =>
  waitFor(`${name} ${value}`, async () => ((await world.faults())[0]?.[name] === value ? true : undefined))

const setPosition = (world) => world.send('POST', SET_POSITION, { body: '{"time":30}' })
const beginSetPosition = (world) => world.begin('POST', SET_POSITION, { body: '{"time":30}' })
const position = async (world) => (await get(world, POSITION)).json.start_from
const names = (list) => list.files.map((file) => file.name)

const sorted = (_, value) =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)))
    : value

/** Everything that a client or a test can see, without what differs by design. */
async function view(world) {
  const parts = []
  for (const [path, secret] of [
    ['/_putemu/log', world.secret],
    ['/_putemu/fault', world.secret],
    ['/v2/account/info?download_token=1', world.token],
    ['/v2/config', world.token],
    ['/v2/trash/list', world.token],
    ...[0, 101, 102, 103].map((folder) => [`/v2/files/list?parent_id=${folder}`, world.token]),
  ]) {
    parts.push((await world.get(path, secret)).json ?? null)
  }
  assert.ok(world.token.endsWith('-token'))
  const name = world.token.slice(0, -'-token'.length)
  return JSON.stringify(parts, sorted).replaceAll(world.url, 'URL').replaceAll(name, 'NAME')
}

test('faults::an_error_acts_on_its_operation_as_often_as_asked', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.list', effect: { status: 503 }, times: 2 })
  const reply = await get(world, LIST)
  assert.deepEqual([reply.status, reply.json.error_type], [503, 'PUTEMU_FAULT'])
  assert.equal(await statusOf(world, POSITION), 200)
  assert.deepEqual([await statusOf(world, LIST), await statusOf(world, LIST)], [503, 200])
  assert.equal((await log(world))[0].status, 503)

  await setFault(world, { operation: 'files.list', effect: { status: 500 } })
  await setFault(world, { operation: 'files.list', effect: { status: 502 } })
  assert.deepEqual([await statusOf(world, LIST), await statusOf(world, LIST)], [502, 502])
  assert.equal((await control(world, 'POST', 'fault/clear')).status, 200)
  assert.equal(await statusOf(world, LIST), 200)
})

test('faults::an_unreachable_file_has_its_own_hls_error', async (t) => {
  const world = await start(t)
  await works(world, ['fault', 'files.hls', 'file_not_reachable', '--file', '1001', '--times', '1'])
  const { status, json } = await get(world, '/v2/files/1001/hls/media.m3u8?oauth_token=putemu-token')
  assert.equal(status, 503)
  assert.equal(json.status, 'ERROR')
  assert.equal(json.status_code, 503)
  assert.equal(json.error_type, 'FILE_NOT_REACHABLE')
  assert.ok((await master(world, 1001)).startsWith('#EXTM3U'))
  const invalid = { operation: 'files.list', effect: 'file_not_reachable' }
  assert.equal((await control(world, 'POST', 'fault', invalid)).status, 400)
})

test('faults::status_faults_can_send_retry_after', async (t) => {
  const world = await start(t)
  await setFault(world, {
    operation: 'files.list', effect: { status: 429 }, retry_after_seconds: 60, times: 1,
  })
  const reply = await get(world, LIST)
  assert.equal(reply.status, 429)
  assert.equal(reply.headers['retry-after'], '60')
  assert.equal(reply.json.error_type, 'PUTEMU_FAULT')
  assert.deepEqual((await log(world))[0].fault, { status: 429 })
  const next = await get(world, LIST)
  assert.equal(next.status, 200)
  assert.ok(!('retry-after' in next.headers))

  await works(world, [
    'fault', 'files.list', 'status=503', '--retry-after-seconds', '0', '--times', '1',
  ])
  assert.equal((await get(world, LIST)).headers['retry-after'], '0')
  await setFault(world, { operation: 'files.list', effect: { status: 429 } })
  assert.ok(!('retry-after' in (await get(world, LIST)).headers))
})

test('faults::retry_after_needs_a_status_and_whole_seconds', async (t) => {
  const world = await start(t)
  for (const [effect, seconds] of [
    ['hold', 0],
    [{ status: 200 }, 1],
    [{ status: 429 }, -1],
    [{ status: 429 }, 1.5],
    [{ status: 429 }, '60'],
  ]) {
    const fault = { operation: 'files.list', effect, retry_after_seconds: seconds }
    assert.equal((await control(world, 'POST', 'fault', fault)).status, 400, JSON.stringify(fault))
  }
})

test('faults::the_commands_break_and_reset', async (t) => {
  const world = await start(t)
  for (const [effect, status] of [['status=503', 503], ['delay_ms=1', 200]]) {
    await works(world, ['fault', 'files.list', effect, '--times', '1'])
    assert.deepEqual([await statusOf(world, LIST), await statusOf(world, LIST)], [status, 200])
  }
  for (const effect of ['status=many', 'status=200', 'nothing']) {
    const output = await run(world, ['fault', 'files.list', effect])
    assert.notEqual(output.code, 0, effect)
    assert.equal(output.signal, null, effect)
  }
  await works(world, ['fault', 'files.list', 'lose_reply'])
  await works(world, ['reset'])
  assert.equal(await statusOf(world, LIST), 200)
  assert.equal((await log(world)).length, 1)
})

test('faults::a_wrong_fault_is_refused', async (t) => {
  const world = await start(t)
  for (const fault of [
    { operation: 'files.nope', effect: 'hold' },
    { operation: 'files.list', effect: { status: 200 } },
    { operation: 'files.list', effect: { bytes_per_second: 0 } },
    { operation: 'files.list', effect: 'hold', time: 1 },
    { operation: 'files.list' },
  ]) {
    assert.equal((await control(world, 'POST', 'fault', fault)).status, 400, JSON.stringify(fault))
  }
  assert.equal(await statusOf(world, LIST), 200)
})

test('faults::a_delay_comes_before_the_reply', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.list', effect: { delay_ms: 300 } })
  const began = performance.now()
  assert.equal(await statusOf(world, LIST), 200)
  assert.ok(performance.now() - began >= 300)
})

test('faults::a_slow_link_takes_its_time_and_loses_nothing', async (t) => {
  const world = await start(t)
  await videoFault(world, { bytes_per_second: VIDEO.length * 2 })
  const began = performance.now()
  const bytes = await wholeVideo(world)
  assert.ok(performance.now() - began >= 450)
  assert.ok(bytes.equals(VIDEO))
})

test('faults::a_cut_reply_ends_early', async (t) => {
  const world = await start(t)
  for (const limit of [0, 1000, 300_000]) {
    await videoFault(world, { cut_after: limit })
    const bytes = await videoUntilEnd(world)
    assert.ok(bytes.equals(VIDEO.subarray(0, limit)), `${bytes.length} of ${limit}`)
  }
})

test('faults::a_stalled_reply_stays_open_and_silent', async (t) => {
  const world = await start(t)
  await videoFault(world, { stall_after: 1000 })
  const stream = await openVideo(world)
  assert.deepEqual(await stream.exact(1000), VIDEO.subarray(0, 1000))
  await stream.silent(300)
})

test('faults::a_changed_byte_is_the_only_difference', async (t) => {
  const world = await start(t)
  await videoFault(world, { change_byte: 70_000 })
  const bytes = await wholeVideo(world)
  const changed = []
  for (let i = 0; i < bytes.length; i += 1) if (bytes[i] !== VIDEO[i]) changed.push(i)
  assert.deepEqual(changed, [70_000])
})

test('faults::a_lost_reply_still_does_its_work', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.start-from.set', effect: 'lose_reply' })
  const body = '{"time":30}'
  const stream = open(world,
    `POST ${SET_POSITION} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n` +
    `Content-Length: ${body.length}\r\n\r\n${body}`)
  assert.equal((await stream.rest()).toString(), '')
  assert.equal(await position(world), 30)
})

test('faults::a_reply_without_a_body_gets_lost_but_not_cut', async (t) => {
  const world = await start(t)
  await videoFault(world, 'lose_reply', { times: 1 })
  assert.equal(await head(world), '')
  assert.ok((await head(world)).startsWith('HTTP/1.1 200'))

  for (const effect of [{ cut_after: 0 }, { stall_after: 0 }, { bytes_per_second: 1 }, { change_byte: 0 }]) {
    await videoFault(world, effect, { times: 1 })
    assert.ok((await head(world)).startsWith('HTTP/1.1 200'), JSON.stringify(effect))
    const [fault] = await world.faults()
    assert.deepEqual([fault.times, fault.acted], [1, 0])
  }
  await videoFault(world, { cut_after: VIDEO.length }, { times: 1 })
  await wholeVideo(world)
  assert.equal((await world.faults())[0].acted, 0)
  await videoFault(world, { cut_after: 9 })
  await videoUntilEnd(world)
  assert.equal((await world.faults())[0].acted, 1)
})

test('faults::faults_of_a_situation_act_in_their_order', async (t) => {
  const first = await start(t)
  const faults = [{ cut_after: 9 }, { status: 503 }, 'lose_reply']
    .map((effect) => ({ operation: 'media.content', effect, times: 1 }))
  const world = await first.world({ situation: { faults } })
  assert.ok((await head(world)).startsWith('HTTP/1.1 200'))
  assert.equal((await world.faults()).length, 3, 'a HEAD has no bytes to cut, so the cut still waits')
  assert.deepEqual(await videoUntilEnd(world), VIDEO.subarray(0, 9))
  assert.ok((await head(world)).startsWith('HTTP/1.1 503'))
  assert.equal(await head(world), '')
  assert.ok((await head(world)).startsWith('HTTP/1.1 200'))
})

test('faults::a_held_request_waits_for_its_release', async (t) => {
  const world = await start(t)
  const operation = 'files.start-from.set'
  for (const [name, body, answer] of [
    ['fault/release', { operation }, { released: 1 }],
    ['fault/clear', undefined, { done: true }],
  ]) {
    await world.send('POST', SET_POSITION, { body: '{"time":0}' })
    await setFault(world, { operation, effect: 'hold', times: 1 })
    const held = beginSetPosition(world)
    await waitForFault(world, 'waiting', 1)
    assert.equal(await position(world), 0)
    const reply = await control(world, 'POST', name, body)
    assert.deepEqual([reply.status, reply.json], [200, answer])
    assert.equal((await held.done).status, 200)
    assert.equal(await position(world), 30)
    assert.equal((await setPosition(world)).status, 200)
  }
})

test('faults::a_held_reply_arrives_with_old_content', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.list', effect: 'hold_reply', times: 1 })
  const old = world.begin('GET', `/v2/files/list?parent_id=0&oauth_token=${world.token}`)
  await waitForFault(world, 'waiting', 1)
  assert.equal((await world.post('/v2/files/delete', { file_ids: '101' })).status, 200)
  assert.deepEqual((await control(world, 'POST', 'fault/release', { operation: 'files.list' })).json, { released: 1 })
  assert.deepEqual(names((await old.done).json), ['Films', 'Shows'])
  assert.deepEqual(names((await read(world, '/v2/files/list?parent_id=0')).json), ['Shows'])
})

test('faults::a_new_fault_leaves_a_held_request_alone', async (t) => {
  const operation = 'files.start-from.set'
  for (const times of [1, null]) {
    const world = await start(t)
    await setFault(world, { operation, effect: 'hold', times })
    const held = beginSetPosition(world)
    await waitForFault(world, 'waiting', 1)
    await setFault(world, { operation, effect: { status: 503 } })
    assert.equal((await setPosition(world)).status, 503)
    assert.equal(await position(world), 0)
    assert.deepEqual((await control(world, 'POST', 'fault/release', { operation })).json, { released: 1 })
    assert.equal((await held.done).status, 200)
    assert.equal(await position(world), 30)
  }
})

test('faults::a_part_of_a_file_is_only_that_part', async (t) => {
  const world = await start(t)
  const reply = await world.send('GET', world.path(world.video), { headers: { range: 'bytes=1000-1999' } })
  assert.equal(reply.status, 206)
  assert.equal(reply.headers['content-range'], `bytes 1000-1999/${VIDEO.length}`)
  assert.ok(reply.bytes.equals(VIDEO.subarray(1000, 2000)))
})

test('faults::the_log_names_the_fault_that_acted', async (t) => {
  const world = await start(t)
  for (const effect of [
    'lose_reply',
    { status: 503 },
    { delay_ms: 1 },
    { cut_after: 9 },
    { change_byte: 9 },
    { bytes_per_second: 100_000_000 },
    { cut_after: VIDEO.length },
  ]) {
    await world.reset()
    await videoFault(world, effect, { times: 1 })
    const path = world.path(world.video)
    for (let count = 0; count < 2; count += 1) {
      await open(world, `GET ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n`)
        .rest({ reset: true })
    }
    const named = (await log(world)).map((entry) => entry.fault ?? null)
    const acts = effect.cut_after !== VIDEO.length
    assert.deepEqual(named, [acts ? effect : null, null])
  }
})

test('faults::a_cut_waits_for_a_request_that_reaches_it', async (t) => {
  const world = await start(t)
  const effect = { cut_after: VIDEO.length - 1 }
  await videoFault(world, 'hold_reply', { times: 1 })
  const held = head(world)
  // A test that fails before it reads the reply must not end the whole run.
  held.catch(() => {})
  await waitForFault(world, 'waiting', 1)
  await videoFault(world, effect, { times: 1 })
  await world.release('media.content')
  assert.ok((await held).startsWith('HTTP/1.1 200'))
  assert.ok((await head(world)).startsWith('HTTP/1.1 200'))
  assert.equal((await videoUntilEnd(world)).length, VIDEO.length - 1)
  assert.deepEqual((await log(world)).at(-1).fault, effect)
})

test('faults::a_fault_does_not_hide_an_unknown_field', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.delete', effect: { status: 500 } })
  const reply = await world.post('/v2/files/delete', { file_ids: '1001', invented: '1' })
  assert.equal(reply.status, 500)
  assert.deepEqual((await log(world))[0].unknown_options, ['invented'])
})

async function text(world, link) {
  const reply = await get(world, world.path(link))
  assert.equal(reply.status, 200, link)
  return reply.bytes.toString()
}

const addresses = (playlist) => playlist.split(/["\n]/).filter((part) => part.startsWith('http'))

const master = (world, file) =>
  text(world, `${world.url}/v2/files/${file}/hls/media.m3u8?oauth_token=${world.token}`)

/** Plays like a client: the stream, its playlist and then the segments. */
async function segments(world, file) {
  return addresses(await text(world, addresses(await master(world, file))[0]))
}

async function audioSegments(world, file, track) {
  const playlist = addresses(await master(world, file)).find((url) => url.includes(`/index-a${track}.m3u8`))
  assert.ok(playlist, `no audio track ${track}`)
  return addresses(await text(world, playlist))
}

test('faults::one_segment_fails_and_its_neighbors_play', async (t) => {
  const world = await start(t)
  await works(world, [
    'fault', 'media.hls.segment', 'status=404', '--file', '1001', '--segment', '3', '--times', '1',
  ])
  const urls = await segments(world, 1001)
  assert.ok(urls.length >= 3)
  const play = async () => {
    const statuses = []
    for (const url of urls) statuses.push(await statusOf(world, world.path(url)))
    return statuses
  }
  const whole = urls.map(() => 200)
  assert.deepEqual(await play(), whole.with(2, 404))
  assert.deepEqual(await play(), whole)
  const named = (await log(world)).filter((entry) => (entry.fault ?? null) !== null)
  assert.equal(named.length, 1)
  assert.deepEqual([named[0].file, named[0].segment], [1001, 3])
})

test('faults::a_video_segment_fault_does_not_touch_the_audio_track', async (t) => {
  const world = await start(t, ['--situation', 'multi-audio'])
  const video = await segments(world, 1001)
  const audio = await audioSegments(world, 1001, 1)
  assert.ok(audio[0].includes('/hls/stream-audio/'))
  await works(world, [
    'fault', 'media.hls.segment', 'status=404', '--file', '1001', '--segment', '1', '--times', '1',
  ])
  assert.equal(await statusOf(world, world.path(audio[0])), 200)
  assert.equal(await statusOf(world, world.path(video[0])), 404)
  assert.equal(await statusOf(world, world.path(video[0])), 200)
})

test('faults::the_fault_that_names_more_comes_first', async (t) => {
  const world = await start(t)
  const list = async (folder) => (await read(world, `/v2/files/list?parent_id=${folder}`)).status
  const breakList = (status, more) =>
    setFault(world, { operation: 'files.list', effect: { status }, ...more })
  await breakList(500, {})
  await breakList(501, { file: 101, times: 1 })
  await breakList(502, { file: 102 })
  await breakList(503, { file: 102 })
  assert.deepEqual(
    [await list(0), await list(101), await list(101), await list(102)],
    [500, 501, 500, 503],
  )
  for (const root of ['', '?parent_id=0', '?parent_id=', '?parent_id=films']) {
    await breakList(504, { file: 0, times: 1 })
    assert.equal((await read(world, `/v2/files/list${root}`)).status, 504, root)
  }

  await breakList(504, { times: 1 })
  assert.deepEqual([await list(102), await list(102)], [504, 200], 'it replaces all of them')
})

test('faults::a_fault_names_only_what_a_request_can_name', async (t) => {
  const world = await start(t)
  for (const [operation, more, reason] of [
    ['account.info', { file: 1001 }, 'does not name one file'],
    ['transfers.details', { file: 1 }, 'does not name one file'],
    ['files.hls', { segment: 1 }, 'has no segments'],
    ['media.hls.segment', { segment: 0 }, 'from 1 to'],
    ['media.hls.segment', { segment: 999 }, 'from 1 to'],
    ['media.hls.audio-segment', { segment: 999 }, 'from 1 to'],
    ['media.hls.subtitle-segment', { segment: 2 }, 'from 1 to 1'],
  ]) {
    const reply = await control(world, 'POST', 'fault', { operation, effect: 'hold', ...more })
    assert.equal(reply.status, 400, operation)
    assert.ok(reply.json.error.includes(reason), `${operation}: ${reply.json.error}`)
  }
  for (const operation of [
    'media.content',
    'files.details',
    'media.hls.subtitles',
    'media.hls.audio',
    'media.hls.audio-segment',
  ]) {
    await setFault(world, { operation, effect: 'hold', file: 1001 })
  }
})

test('reset::a_reset_in_the_middle_of_a_video_gives_a_new_world', async (t) => {
  const first = await start(t)
  const used = await first.world({})
  await videoFault(used, { bytes_per_second: 50_000 })
  await setFault(used, { operation: 'files.next', effect: { status: 503 } })
  assert.equal((await control(used, 'POST', 'clock', { now: '2030-02-03T04:05:06Z' })).status, 200)
  await used.send('PUT', `/v2/config/theme?oauth_token=${used.token}`, { body: '{"value":"dark"}' })
  await used.post('/v2/files/1001/start-from/set', { time: 30 })
  const { code } = (await get(used, '/v2/oauth2/oob/code?app_id=1')).json

  const video = await openVideo(used)
  const begun = await video.exact(1000)
  assert.ok((await view(used)).includes('2030-02-03T04:05:06'))
  await used.reset()
  const length = begun.length + (await video.rest({ reset: true })).length
  assert.ok(length < VIDEO.length / 2, String(length))

  const fresh = await first.world({})
  assert.equal(await view(used), await view(fresh))
  assert.equal(await statusOf(used, used.path(used.video)), 200)
  assert.ok(!(await view(used)).includes('2030-02-03'))
  assert.equal(typeof code, 'string')
  assert.equal(await statusOf(used, `/v2/oauth2/oob/code/${code}`), 404)
})

test('reset::a_delayed_request_gets_an_error_and_changes_nothing', async (t) => {
  const world = await start(t)
  await setFault(world, { operation: 'files.start-from.set', effect: { delay_ms: 60_000 } })
  const delayed = world.beginPosition(30)
  await waitForFault(world, 'acted', 1)
  await world.reset()
  const { status, json } = await delayed.done
  assert.deepEqual([status, json.error_type], [503, 'PUTEMU_RESET'])
  assert.equal(await position(world), 0)
})

test('reset::a_control_that_began_before_the_reset_changes_nothing', async (t) => {
  const world = await start(t)
  const untouched = await view(world)
  for (const [name, body] of [
    ['fault', { operation: 'files.list', effect: { status: 503 } }],
    ['clock', { now: '2030-02-03T04:05:06Z' }],
  ]) {
    await world.reset()
    const sent = JSON.stringify(body)
    const late = await beginControl(world, name, sent.length)
    await world.reset()
    late.write(sent)
    assert.equal(await late.status(), 400, name)
    assert.equal(await view(world), untouched, name)
  }

  const newCode = async () => {
    const { code } = (await get(world, '/v2/oauth2/oob/code?app_id=1')).json
    assert.equal(typeof code, 'string')
    return code
  }
  const known = await newCode()
  await world.reset()
  for (const [name, body] of [
    ['fault/clear', {}],
    ['fault/release', { operation: 'files.list' }],
    ['approve', { code: known }],
    ['links/expire', {}],
    ['reset', {}],
  ]) {
    const sent = JSON.stringify(body)
    const late = await beginControl(world, name, sent.length)
    await world.reset()
    assert.equal(await newCode(), known)
    await setFault(world, { operation: 'files.list', effect: 'hold' })
    const held = world.begin('GET', `/v2/files/list?oauth_token=${world.token}`)
    await waitForFault(world, 'waiting', 1)
    late.write(sent)
    assert.equal(await late.status(), 400, name)
    await waitForFault(world, 'waiting', 1)
    const token = (await get(world, `/v2/oauth2/oob/code/${known}`)).json
    assert.equal(token.oauth_token ?? null, null, name)
    await control(world, 'POST', 'fault/clear')
    assert.equal((await held.done).status, 200, name)
  }
})

test('reset::a_question_from_before_the_reset_hears_nothing_new', async (t) => {
  const world = await start(t, ['--record'])
  for (const [method, name] of [
    ['GET', 'log'],
    ['GET', 'records'],
    ['GET', 'fault'],
    ['POST', 'world'],
  ]) {
    const late = await beginControl(world, name, 2, method)
    await world.reset()
    late.write('{}')
    assert.equal(await late.status(), 400, name)
  }
})
