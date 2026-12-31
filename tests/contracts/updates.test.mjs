// Live updates, and any order of events before a reset.
//
// `orders` is a property: it draws steps, checks them against a model and shrinks a failure.
// These variables work as they do in Tear (https://github.com/anomalyco/tear):
//
//   PBT_SEED=<u64>          draws the same steps again
//   PBT_REPLAY=tpbt2_...    runs only the case of a token that a failure printed
//   PBT_MAX_RUNS=<n>        changes the number of runs
//   PBT_PROFILE=nightly     searches and shrinks for longer
//   PBT_STATS=1             prints how often each label was seen
//   PBT_FAILURE_DIR=<path>  keeps failures there instead of .tear-failures, or nowhere with `none`

import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

import { DEADLINE, SET_POSITION, VIDEO, start, waitFor } from './harness.mjs'

const ROOT = fileURLToPath(new URL('../../', import.meta.url))
const COUNTER = readFileSync(join(ROOT, 'assets/counter.mp4'))

// ---------------------------------------------------------------------------------------------
// Connections

/** Bytes that came and nobody read yet. */
class Inbox {
  bytes = Buffer.alloc(0)
  ended = false
  error = undefined
  #wake = () => {}

  push(chunk) {
    this.bytes = Buffer.concat([this.bytes, chunk])
    this.#wake()
  }

  end(error) {
    if (!this.ended) this.error = error
    this.ended = true
    this.#wake()
  }

  /** Waits for more bytes or the end. Returns false when neither came in time. */
  async more(time) {
    const { length } = this.bytes
    if (this.ended) return true
    let timer
    await new Promise((resolve) => {
      this.#wake = resolve
      timer = setTimeout(resolve, Math.max(0, time))
    })
    clearTimeout(timer)
    this.#wake = () => {}
    return this.ended || this.bytes.length > length
  }

  take(length) {
    const taken = this.bytes.subarray(0, length)
    this.bytes = this.bytes.subarray(length)
    return taken
  }
}

/** One plain connection. A connection that stays silent is a failure. */
class Wire {
  constructor(world, request) {
    this.inbox = new Inbox()
    this.socket = net.connect({ host: '127.0.0.1', port: world.port, noDelay: true })
    this.socket.on('data', (chunk) => this.inbox.push(chunk))
    this.socket.on('end', () => this.inbox.end())
    this.socket.on('error', (error) => this.inbox.end(error))
    this.socket.on('close', () => this.inbox.end())
    this.write(request)
  }

  write(text) {
    this.socket.write(text)
  }

  leave() {
    this.socket.destroy()
  }

  async exactly(length) {
    while (this.inbox.bytes.length < length) {
      assert.ok(!this.inbox.ended, `the connection ended early: ${this.inbox.error ?? ''}`)
      assert.ok(await this.inbox.more(DEADLINE), 'the connection is silent')
    }
    return this.inbox.take(length)
  }

  async head() {
    let head = ''
    while (!head.endsWith('\r\n\r\n')) head += (await this.exactly(1)).toString('latin1')
    return head
  }

  /** Reads until the emulator ends the connection. */
  async rest() {
    while (!this.inbox.ended) assert.ok(await this.inbox.more(DEADLINE), 'the connection is silent')
    if (this.inbox.error) assert.equal(this.inbox.error.code, 'ECONNRESET')
    return this.inbox.take(this.inbox.bytes.length)
  }

  /** Reads a reply to its end and returns its status. A reset is a failure here. */
  async status() {
    const reply = (await this.rest()).toString()
    assert.equal(this.inbox.error, undefined)
    const status = reply.split(' ')[1] ?? ''
    assert.match(status, /^\d+$/)
    return Number(status)
  }
}

/** The live updates of one client, read like SockJS reads them. */
class Client {
  static async open(world, session) {
    const client = new Client()
    client.world = world
    client.session = `/socket/sockjs/000/${session}`
    client.inbox = new Inbox()
    const reply = await new Promise((resolve, reject) => {
      client.request = http.request({
        host: '127.0.0.1', port: world.port, method: 'POST', agent: false,
        path: `${client.session}/xhr_streaming?t=1`, headers: { 'content-length': 0 },
      })
      client.request.setTimeout(DEADLINE, () => client.request.destroy(new Error('no reply')))
      client.request.on('error', (error) => {
        client.inbox.end(error)
        reject(error)
      })
      client.request.on('response', resolve)
      client.request.end()
    })
    client.request.setTimeout(0)
    world.emulator.clients?.add(client)
    reply.on('data', (chunk) => client.inbox.push(chunk))
    reply.on('end', () => client.inbox.end())
    reply.on('error', (error) => client.inbox.end(error))
    client.end = performance.now() + DEADLINE
    assert.equal(reply.statusCode, 200)
    assert.equal(await client.raw(), 'h'.repeat(2048))
    return client
  }

  static async signedIn(world, session) {
    const client = await Client.open(world, session)
    assert.equal(await client.line(), 'o')
    assert.equal(await client.send(['putemu-push-token']), 204)
    return client
  }

  async send(messages) {
    const reply = await this.world.send('POST', `${this.session}/xhr_send?t=1`, {
      headers: { 'content-type': 'text/plain' }, body: JSON.stringify(messages),
    })
    return reply.status
  }

  /**
   * The next line. `undefined` when the reply ended, and `null` when it is still open and silent
   * at the deadline of the whole reply.
   */
  async raw() {
    for (;;) {
      const end = this.inbox.bytes.indexOf(10)
      if (end >= 0) return this.inbox.take(end + 1).subarray(0, end).toString().replace(/\r$/, '')
      if (this.inbox.ended) {
        // A last line without its end still counts when the reply is complete.
        const last = this.inbox.take(this.inbox.bytes.length).toString()
        return last === '' || this.inbox.error ? undefined : last
      }
      const left = this.end - performance.now()
      if (left <= 0 || !(await this.inbox.more(left))) return null
    }
  }

  /** The next line that is not a heartbeat. */
  async next() {
    for (;;) {
      const line = await this.raw()
      if (line !== 'h') return line
    }
  }

  async line() {
    const line = await this.next()
    assert.equal(typeof line, 'string', 'the updates ended')
    return line
  }

  /** The emulator ended the reply, and nothing but heartbeats came before that. */
  async ends() {
    assert.equal(await this.next(), undefined)
  }

  /** Reads until this update comes. */
  async waitFor(name) {
    const end = performance.now() + DEADLINE
    while (performance.now() < end) {
      const line = await this.line()
      assert.equal(line[0], 'a', line)
      for (const text of JSON.parse(line.slice(1))) {
        const update = JSON.parse(text)
        if (update.type === name) return update.value
      }
    }
    assert.fail(`no ${name}`)
  }

  leave() {
    this.request.destroy()
  }
}

/** A world whose update clients leave when the test ends. */
async function startWithClients(t) {
  const world = await start(t)
  const clients = new Set()
  world.emulator.clients = clients
  // Runs after the emulator has stopped, so a client that is still open cannot hide a bad stop.
  t.after(() => clients.forEach((client) => client.leave()))
  return world
}

/** Asks with the token in the link, as the account that is signed in from the start. */
const read = (world, path) => (
  world.get(`${path}${path.includes('?') ? '&' : '?'}oauth_token=${world.token}`, null)
)
const at = (world, time) => world.at(`2030-01-01T${time}Z`)

// ---------------------------------------------------------------------------------------------
// updates

test('updates::says_that_there_is_no_web_socket', async (t) => {
  const world = await startWithClients(t)
  const { status, json } = await world.get('/socket/sockjs/info?t=1', null)
  assert.equal(status, 200)
  assert.equal(json.websocket, false)
})

test('updates::hears_how_the_clock_moves_a_transfer', async (t) => {
  const world = await startWithClients(t)
  await at(world, '10:00:00')
  const client = await Client.signedIn(world, 'one')
  const url = 'https://example.com/Tide.mkv'
  const added = (await world.post('/v2/transfers/add', { url })).json
  let created = await client.waitFor('transfer_create')
  assert.ok(added.transfer)
  assert.deepEqual(created, added.transfer)
  await world.post('/v2/transfers/cancel', { transfer_ids: JSON.stringify(added.transfer.id) })
  assert.equal(await client.waitFor('transfers_count'), 0)
  await world.post('/v2/transfers/add', { url })
  created = await client.waitFor('transfer_create')
  await at(world, '10:00:07')
  assert.equal((await client.waitFor('transfer_update')).percent_done, 50)
  await at(world, '10:01:00')
  const file = await client.waitFor('file_create')
  assert.equal(file.name, 'Tide.mkv')
  assert.ok(file.icon.startsWith(world.url), file.icon)

  const { id } = file
  await world.post(`/v2/files/${id}/mp4`, {})
  assert.deepEqual(await client.waitFor('mp4_update'), { id, status: 'IN_QUEUE' })
  await at(world, '10:02:00')
  assert.equal((await client.waitFor('mp4_update')).status, 'COMPLETED')
  await world.post('/v2/transfers/clean', {})
  assert.notEqual(created.id, undefined)
  assert.equal((await client.waitFor('transfer_delete')).id, created.id)
})

test('updates::hears_what_other_clients_do_to_files', async (t) => {
  const world = await startWithClients(t)
  const client = await Client.signedIn(world, 'one')
  await world.post('/v2/files/rename', { file_id: VIDEO, name: 'New.mp4' })
  const updated = await client.waitFor('file_update')
  assert.equal(updated.id, VIDEO)
  assert.equal(updated.name, 'New.mp4')
  await world.post('/v2/files/move', { file_ids: '1001', parent_id: 102 })
  const moved = await client.waitFor('file_move')
  assert.deepEqual([moved.id, moved.old_parent_id, moved.parent_id], [VIDEO, 101, 102])
  await world.post('/v2/files/delete', { file_ids: '1001' })
  assert.equal((await client.waitFor('file_delete')).id, VIDEO)
})

test('updates::a_client_that_comes_back_hears_what_it_missed', async (t) => {
  const world = await startWithClients(t)
  const old = await Client.signedIn(world, 'one')
  const first = await Client.open(world, 'one')
  assert.ok((await old.line()).startsWith('c[2010,'))
  await old.ends()
  first.leave()
  await world.post('/v2/files/delete', { file_ids: '1001' })
  const second = await Client.open(world, 'one')
  assert.equal((await second.waitFor('file_delete')).id, VIDEO)
})

test('updates::refuses_a_wrong_token_and_other_messages', async (t) => {
  const world = await startWithClients(t)
  const wrong = await Client.open(world, 'one')
  assert.equal(await wrong.line(), 'o')
  assert.equal(await wrong.send(['nope']), 204)
  assert.equal(await wrong.send(['putemu-push-token']), 404)
  assert.equal(await wrong.line(), 'c[4001,"Unauthorized"]')
  await wrong.ends()
  assert.equal(await wrong.send(['putemu-push-token']), 404)

  const client = await Client.signedIn(world, 'two')
  assert.equal(await client.send(['{"type":"custom"}']), 501)
})

test('updates::a_reset_and_faults_end_updates', async (t) => {
  const world = await startWithClients(t)
  const client = await Client.signedIn(world, 'one')
  await world.reset()
  await client.ends()
  assert.equal(await client.send(['putemu-push-token']), 404)

  await world.fault('updates.open', { cut_after: 2051 }, { times: 1 })
  const cut = await Client.signedIn(world, 'two')
  // A cut at the end of the opening frame must close before the next heartbeat.
  cut.end = performance.now() + 2000
  await cut.ends()

  await world.fault('updates.open', { stall_after: 2051 })
  const stalled = await Client.signedIn(world, 'three')
  await world.post('/v2/files/delete', { file_ids: '1001' })
  const began = performance.now()
  // Only the client gives up on a stalled reply.
  assert.equal(await stalled.next(), null)
  assert.ok(performance.now() - began > 2000)
})

test('updates::a_fault_on_a_byte_that_never_comes_does_not_count', async (t) => {
  const world = await startWithClients(t)
  await world.fault('updates.open', { change_byte: 1_000_000 }, { times: 1 })
  const client = await Client.signedIn(world, 'one')
  client.leave()
  const [fault] = await world.faults()
  assert.equal(fault.times, 1)
  assert.equal(fault.acted, 0)
})

test('updates::closing_a_world_ends_its_updates', async (t) => {
  const first = await startWithClients(t)
  const world = await first.world({})
  const client = await Client.signedIn(world, 'one')
  await world.control('POST', 'close')
  await client.ends()
})

test('updates::a_quiet_connection_beats', async (t) => {
  const world = await startWithClients(t)
  const client = await Client.signedIn(world, 'one')
  const began = performance.now()
  assert.equal(await client.raw(), 'h')
  const quiet = performance.now() - began
  assert.ok(quiet < 12_000, `${quiet} ms`)
})

// ---------------------------------------------------------------------------------------------
// Properties. This follows the specification of Tear 0.4.0 (pbt/spec), so a seed draws the same
// steps, a failure shrinks to the same case and Tear reads the tokens. It has only what this file
// needs: every choice shrinks toward 0, and the only generator is a list of weighted names.

const U64 = (1n << 64n) - 1n
const RUN_SEED = 0x52554e5f53454544n
const ARG = 0
const COLLECTION = 1
const ELEM = 2
const ALT = 3
const MAX_CHOICES = 65_536
const PROFILES = {
  pr: { runs: 100, trials: 1000, stalls: 200, slowCase: 2000, budget: 30_000 },
  nightly: { runs: 1000, trials: 5000, stalls: 500, slowCase: 10_000, budget: Infinity },
}

/** SplitMix64. */
class Random {
  constructor(seed) {
    this.state = seed
  }

  next() {
    this.state = (this.state + 0x9e3779b97f4a7c15n) & U64
    let z = this.state
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & U64
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & U64
    return z ^ (z >> 31n)
  }

  below(width) {
    if (width === 1) return 0
    const wide = BigInt(width)
    const threshold = (U64 + 1n - wide) % wide
    for (;;) {
      const drawn = this.next()
      if (drawn >= threshold) return Number(drawn % wide)
    }
  }

  chance(p) {
    if (p <= 0) return false
    if (p >= 1) return true
    return this.below(2 ** 53) < p * 2 ** 53
  }
}

const mix = (value) => new Random(value).next()
const trialSeed = (seed, attempt) => mix(mix(seed ^ RUN_SEED) ^ BigInt(attempt))

/** Where choices come from: a seed, or a tape. It records what was chosen. */
class Choices {
  atoms = []
  spans = []
  #open = []

  constructor({ seed, tape }) {
    this.random = seed === undefined ? undefined : new Random(seed)
    this.tape = tape
  }

  record(value, width) {
    this.atoms.push({ value, width })
    return value
  }

  /** The next choice of the tape, clamped. A tape that is too short gives the simplest choice. */
  replay(width) {
    return this.record(Math.min(this.tape[this.atoms.length]?.value ?? 0, width - 1), width)
  }

  begin(kind, from = this.atoms.length) {
    const span = { kind, start: from, end: from }
    this.spans.push(span)
    this.#open.push(span)
  }

  end() {
    this.#open.pop().end = this.atoms.length
  }
}

/** Between `min` and `max` names, each as likely as its weight. */
function listOf(weights, min, max) {
  const names = Object.keys(weights)
  const total = Object.values(weights).reduce((sum, weight) => sum + weight, 0)

  const pick = (choices) => {
    choices.begin(ALT)
    let index
    if (choices.random) {
      let ticket = choices.random.below(total)
      index = names.findIndex((name) => (ticket -= weights[name]) < 0)
      choices.record(index, names.length)
    } else {
      index = choices.replay(names.length)
    }
    choices.end()
    return names[index]
  }

  return (choices) => {
    const { random } = choices
    choices.begin(ARG)
    choices.begin(COLLECTION)
    // One list in 16 is as short as it can be, one has one more, and one is long.
    let more = 0
    let oneMore = false
    if (random && min < max) {
      const mode = random.below(16)
      const usual = Math.min(8, max - min)
      if (mode === 1) oneMore = true
      else if (mode === 2) more = 0.95
      else if (mode > 2) more = usual / (usual + 1)
    }
    const list = []
    while (list.length < max) {
      const from = choices.atoms.length
      if (list.length < min) {
        choices.record(0, 1)
      } else {
        const goesOn = random
          ? choices.record(Number(oneMore ? list.length === min : random.chance(more)), 2)
          : choices.replay(2)
        if (goesOn === 0) break
      }
      choices.begin(ELEM, from)
      list.push(pick(choices))
      choices.end()
    }
    choices.end()
    choices.end()
    return list
  }
}

function isSimpler(a, b) {
  if (a.length !== b.length) return a.length < b.length
  const place = a.findIndex((atom, index) => atom.value !== b[index].value)
  return place >= 0 && a[place].value < b[place].value
}

/** Every list with its elements. There is only one list in a case. */
const elementsOf = ({ spans }) => spans.filter((span) => span.kind === ELEM)

/** Makes a failing case as simple as it can be. `run` returns a case with its failure, if any. */
async function shrink(first, run, { trials: maxTrials, stalls: maxStalls }) {
  let best = first
  let trials = 0
  let stalls = 0
  let improved
  const keyOf = (atoms) => atoms.map(({ value, width }) => `${value}/${width}`).join()
  const seen = new Set([keyOf(first.atoms)])
  const canGoOn = () => trials < maxTrials && stalls < maxStalls

  const attempt = async (atoms) => {
    if (!canGoOn() || seen.has(keyOf(atoms))) return false
    seen.add(keyOf(atoms))
    trials += 1
    const found = await run(atoms)
    seen.add(keyOf(found.atoms))
    // Another failure must not take the place of this one.
    if (found.failure?.kind !== first.failure.kind || !isSimpler(found.atoms, best.atoms)) {
      stalls += 1
      return false
    }
    best = found
    stalls = 0
    improved = true
    return true
  }
  const withValues = (changes) => (
    best.atoms.map((atom, index) => (index in changes ? { ...atom, value: changes[index] } : atom))
  )
  const valueAt = (index) => best.atoms[index]?.value ?? 0

  const clearSpans = async () => {
    for (let index = 0; index < best.spans.length && canGoOn(); index += 1) {
      const { kind, start: from, end } = best.spans[index]
      if (kind === ELEM || best.atoms.slice(from, end).every((atom) => atom.value === 0)) continue
      const cleared = best.atoms.map((atom, place) => (
        place >= from && place < end ? { ...atom, value: 0 } : atom
      ))
      if (await attempt(cleared)) index = -1
    }
  }

  const deleteSome = async () => {
    const elements = elementsOf(best)
    const list = best.spans.find((span) => span.kind === COLLECTION)
    const { atoms } = best
    if (elements.length === 0) return false
    // A list that was full has no choice to stop, so a shorter one needs it.
    const stop = elements.at(-1).end === list.end ? [{ value: 0, width: 2 }] : []
    for (let size = Math.max(1, elements.length >> 1); size >= 1; size >>= 1) {
      for (let index = elements.length - size; index >= 0 && canGoOn(); index -= 1) {
        const shorter = [
          ...atoms.slice(0, elements[index].start),
          ...atoms.slice(elements[index + size - 1].end, list.end),
          ...stop,
          ...atoms.slice(list.end),
        ]
        if (await attempt(shorter)) return true
      }
    }
    return false
  }

  const lowerEach = async () => {
    for (let index = 0; index < best.atoms.length && canGoOn(); index += 1) {
      if (valueAt(index) === 0 || (await attempt(withValues({ [index]: 0 })))) continue
      let low = 1
      let high = valueAt(index)
      while (low < high && canGoOn() && valueAt(index) > 0) {
        const middle = low + ((high - low) >> 1)
        if (middle >= best.atoms[index].width) break
        if (await attempt(withValues({ [index]: middle }))) high = valueAt(index)
        else low = middle + 1
      }
    }
  }

  const sortNeighbours = async () => {
    const elements = elementsOf(best)
    for (let index = 0; index + 1 < elements.length && canGoOn(); index += 1) {
      const [left, right] = [elements[index], elements[index + 1]]
      if (left.end !== right.start || right.end > best.atoms.length) continue
      const [a, b] = [left, right].map((span) => best.atoms.slice(span.start, span.end))
      if (!isSimpler(b, a)) continue
      const swapped = [...best.atoms.slice(0, left.start), ...b, ...a, ...best.atoms.slice(right.end)]
      if (await attempt(swapped)) return
    }
  }

  /** Tries the largest change that `limit` allows, then smaller ones. */
  const searchDown = async (limit, change, high) => {
    let low = 1
    while (low <= high && canGoOn()) {
      const middle = low + Math.ceil((high - low) / 2)
      const most = limit()
      if (middle > most) {
        high = most
      } else if (await attempt(change(middle))) {
        low = 1
        high = limit()
        if (high <= 0) return
      } else {
        high = middle - 1
      }
    }
  }

  const changePairs = async () => {
    const free = best.atoms.flatMap((atom, index) => (atom.width === 1 ? [] : [index]))
    for (let p = 0; p < free.length; p += 1) {
      for (let q = p + 1; q < Math.min(free.length, p + 5) && canGoOn(); q += 1) {
        const [i, j] = [free[p], free[q]]
        const exists = () => j < best.atoms.length
        if (!exists()) break
        // Both lower.
        const both = () => (exists() ? Math.min(valueAt(i), valueAt(j)) : 0)
        if (both() > 0 && best.atoms[i].width === best.atoms[j].width) {
          const highest = both()
          if (!(await attempt(withValues({ [i]: 0, [j]: 0 })))) {
            await searchDown(both, (by) => withValues({ [i]: valueAt(i) - by, [j]: valueAt(j) - by }), highest)
          }
        }
        // From the first to the second.
        const room = () => (exists() ? Math.min(valueAt(i), best.atoms[j].width - 1 - valueAt(j)) : 0)
        const move = (by) => withValues({ [i]: valueAt(i) - by, [j]: valueAt(j) + by })
        if (canGoOn() && room() > 0) {
          const most = room()
          if (!(await attempt(move(most)))) await searchDown(room, move, most - 1)
        }
        // The first lower, and the second as high as it can be.
        if (q === p + 1 && canGoOn() && exists() && valueAt(i) > 0) {
          const highest = () => best.atoms[j].width - 1
          if (!(await attempt(withValues({ [i]: 0, [j]: highest() }))) && canGoOn()) {
            await attempt(withValues({ [i]: valueAt(i) - 1, [j]: highest() }))
          }
        }
      }
    }
  }

  do {
    improved = false
    await clearSpans()
    while (canGoOn() && (await deleteSome()));
    await lowerEach()
    await sortNeighbours()
    await changePairs()
  } while (improved && canGoOn())
  return { best, trials }
}

/** The sequential Wilson score test: it fails or passes a share only when it is certain. */
function coverage(runs, hits, percent) {
  const z = 6.1094102
  const share = percent / 100
  if (share === 0) return hits > 0 ? 'met' : 'undecided'
  const p = hits / runs
  const bound = (sign) => (
    (p + (z * z) / (2 * runs) + sign * z * Math.sqrt((p * (1 - p)) / runs + (z * z) / (4 * runs * runs)))
    / (1 + (z * z) / runs)
  )
  if (bound(-1) >= 0.9 * share) return 'met'
  return bound(1) < share ? 'insufficient' : 'undecided'
}

function uleb(value) {
  const bytes = []
  for (; value > 0x7f; value = Math.floor(value / 128)) bytes.push((value % 128) | 0x80)
  return Buffer.from([...bytes, value])
}

function crc32c(bytes) {
  let crc = 0xffffffff
  for (const byte of bytes) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit += 1) crc = crc & 1 ? (crc >>> 1) ^ 0x82f63b78 : crc >>> 1
  }
  return (crc ^ 0xffffffff) >>> 0
}

const withLength = (bytes) => Buffer.concat([uleb(bytes.length), bytes])

function identityOf({ name, file }) {
  let hash = 0x6c62272e07bb014262b821756295c58dn
  for (const byte of Buffer.concat([
    Buffer.from('tear-pbt-identity-v1\n'), withLength(Buffer.from(name)), withLength(Buffer.from(file)),
  ])) {
    hash = ((hash ^ BigInt(byte)) * 0x1000000000000000000013bn) & ((1n << 128n) - 1n)
  }
  return Buffer.from(hash.toString(16).padStart(32, '0'), 'hex')
}

function encodeToken(owner, seed, { atoms, spans }) {
  const seedBytes = Buffer.alloc(8)
  seedBytes.writeBigUInt64BE(seed)
  const fields = [Buffer.from(owner.name), Buffer.from(owner.file), identityOf(owner)]
  const payload = Buffer.concat([
    Buffer.from('TPBT\x02\x00', 'latin1'),
    seedBytes,
    Buffer.from([1, fields.length]),
    ...fields.flatMap((bytes, index) => [uleb(index + 1), withLength(bytes)]),
    uleb(atoms.length),
    ...atoms.flatMap(({ value, width }) => [uleb(value), uleb(width), uleb(0)]),
    uleb(spans.length),
    ...spans.flatMap(({ kind, start: from, end }) => [Buffer.from([kind]), uleb(from), uleb(end - from)]),
  ])
  const check = Buffer.alloc(4)
  check.writeUInt32BE(crc32c(payload))
  return `tpbt2_${Buffer.concat([payload, check]).toString('base64url')}`
}

/** Reads a token of this property. Anything else is an error, never another case. */
function decodeToken(owner, token) {
  assert.ok(token.startsWith('tpbt2_'), 'a replay token starts with tpbt2_')
  const text = token.slice('tpbt2_'.length)
  const bytes = Buffer.from(text, 'base64url')
  const intact = bytes.toString('base64url') === text && bytes.length >= 18
    && crc32c(bytes.subarray(0, -4)) === bytes.readUInt32BE(bytes.length - 4)
  assert.ok(intact, `the replay token is cut off or damaged (${text.length} characters after the prefix)`)
  const payload = bytes.subarray(0, -4)
  assert.equal(payload.toString('latin1', 0, 6), 'TPBT\x02\x00', 'not a token of a property')

  let place = 14
  const byte = () => {
    assert.ok(place < payload.length, 'the replay token ends early')
    return payload[place++]
  }
  const number = () => {
    let value = 0
    for (let scale = 1; ; scale *= 128) {
      const next = byte()
      assert.ok(scale === 1 || next !== 0, 'a number in the replay token is too long')
      value += (next & 0x7f) * scale
      assert.ok(Number.isSafeInteger(value), 'a number in the replay token is too large')
      if (next < 0x80) return value
    }
  }
  assert.equal(byte(), 1, 'an unknown kind of identity')
  const fields = new Map()
  let last = 0
  for (let left = number(); left > 0; left -= 1) {
    const id = number()
    const length = number()
    assert.ok(id > last && place + length <= payload.length, 'a bad identity')
    fields.set(id, payload.subarray(place, place + length))
    last = id
    place += length
  }
  assert.ok(
    fields.get(3)?.equals(identityOf(owner)),
    `this token belongs to '${fields.get(1) ?? 'no property'}' in ${fields.get(2) ?? 'no file'}, `
      + `not '${owner.name}' in ${owner.file}`,
  )
  const count = number()
  assert.ok(count <= MAX_CHOICES, 'too many choices')
  const atoms = Array.from({ length: count }, () => {
    const atom = { value: number(), width: number() }
    assert.equal(number(), 0, "this token doesn't match this property")
    assert.ok(atom.value < atom.width, 'a bad choice')
    return atom
  })
  for (let left = number(); left > 0; left -= 1) {
    const [kind, from, length] = [byte(), number(), number()]
    assert.ok(kind <= 4 && from + length <= count, 'a bad span')
  }
  assert.equal(place, payload.length, 'the replay token has more than a case')
  return { seed: payload.readBigUInt64BE(6), atoms }
}

/** The failures of one property that were not fixed yet, one for each kind. */
function failureStore(folder, name) {
  if (folder === undefined) return { load: () => [], save: () => undefined }
  const stem = name.replace(/[^A-Za-z0-9.-]+/g, '_').replace(/_+/g, '_').replace(/^[_.]+|[_.]+$/g, '')
  const path = join(folder, `${stem}.jsonl`)
  return {
    load() {
      try {
        return readFileSync(path, 'utf8').split('\n').filter(Boolean).map((line) => JSON.parse(line))
      } catch (error) {
        if (error.code === 'ENOENT') return []
        throw error
      }
    },
    save(entries) {
      if (entries.length === 0) {
        rmSync(path, { force: true })
        return undefined
      }
      mkdirSync(dirname(path), { recursive: true })
      const lines = entries.map((entry) => `${JSON.stringify(entry)}\n`).sort()
      writeFileSync(`${path}.${process.pid}`, lines.join(''))
      renameSync(`${path}.${process.pid}`, path)
      return path
    },
  }
}

const isDefect = (error) => (
  [TypeError, ReferenceError, RangeError, SyntaxError].some((kind) => error instanceof kind)
)

class PropertyError extends Error {
  constructor(label, message, details = {}) {
    super(`${label}: ${message}`, { cause: details.cause })
    Object.assign(this, { label, ...details })
  }
}

/**
 * Checks `body(value, collect)` for many drawn values. `cover` has the least share in percent of
 * the runs that must collect each label. While a share is uncertain, more runs follow.
 */
async function checkProperty({ name, file, identityFile = file, draw, cover = {}, body, settings, parallel = 1, say = console.error }) {
  const owner = { name, file: identityFile }
  const { seed, replay, profile, folder, stats } = settings
  const store = failureStore(folder, name)
  const run = async (source) => {
    const choices = new Choices(source)
    const value = draw(choices)
    const labels = new Set()
    const found = { atoms: choices.atoms, spans: choices.spans, value, labels }
    try {
      await body(value, (label) => labels.add(label))
    } catch (error) {
      found.failure = { kind: isDefect(error) ? 'defect' : 'assertion', error }
    }
    return found
  }
  const report = (label, found, token, more = '') => new PropertyError(label, [
    `${found.failure.error?.message ?? found.failure.error}`,
    `  case:   ${JSON.stringify(found.value)}`,
    `  seed:   PBT_SEED=${seed}${more}`,
    `  replay: PBT_REPLAY=${token} node --test --test-name-pattern '${name}$' ${file}`,
  ].join('\n'), { cause: found.failure.error, value: found.value, token })

  if (replay !== undefined) {
    const { seed: drawn, atoms } = decodeToken(owner, replay)
    const found = await run({ tape: atoms })
    // A clamped choice would be another case than the one of the token.
    assert.deepEqual(found.atoms, atoms, "this token doesn't match this property")
    if (found.failure) throw report('replayed', found, encodeToken(owner, drawn, found))
    return { runs: 1, hits: {} }
  }

  let failed
  const saved = store.load()
  const isMine = (entry) => entry.testId === name
  const replayed = new Set()
  for (const entry of saved.filter(isMine)) {
    replayed.add(entry.origin.operator)
    let known
    try {
      known = decodeToken(owner, entry.token)
    } catch {
      continue
    }
    const found = await run({ tape: known.atoms })
    if (found.failure) {
      failed = { found, seed: known.seed }
      break
    }
  }

  const hits = Object.fromEntries(Object.keys(cover).map((label) => [label, 0]))
  const shares = (runs) => Object.entries(cover).map(([label, percent]) => (
    { label, percent, hits: hits[label], status: coverage(runs, hits[label], percent) }
  ))
  let runs = 0
  let target = profile.runs
  let slow = 0
  // Finish the batch before reporting a failure, then replay and shrink it alone.
  // Consume results in draw order, even when later trials finish first.
  const batch = []
  const began = performance.now()
  while (!failed) {
    while (!failed && runs < target) {
      if (!batch.length) {
        const count = Math.min(parallel, target - runs)
        batch.push(...await Promise.all(Array.from({ length: count }, async (_, index) => {
          const own = trialSeed(seed, runs + index)
          const from = performance.now()
          const found = await run({ seed: own })
          return { own, found, elapsed: performance.now() - from }
        })))
      }
      const { own, found, elapsed } = batch.shift()
      if (found.failure) {
        failed = { found, seed: own }
        break
      }
      runs += 1
      for (const label of found.labels) hits[label] = (hits[label] ?? 0) + 1
      if (elapsed > profile.slowCase) {
        slow += 1
        if (slow === 1) say(`a slow run of ${name}: ${Math.round(elapsed)} ms`)
        if (slow === 3) throw new PropertyError('TooSlow', `3 runs took more than ${profile.slowCase} ms (PBT_SEED=${seed})`)
      }
      if (performance.now() - began > profile.budget) {
        throw new PropertyError('TooSlow', `${runs} runs took more than ${profile.budget} ms (PBT_SEED=${seed})`)
      }
    }
    if (failed) break
    const now = shares(runs)
    const isOpen = now.every(({ status }) => status !== 'insufficient')
      && now.some(({ status }) => status === 'undecided')
    if (!isOpen || target >= profile.runs * 100) break
    target = Math.min(target + 100, profile.runs * 100)
  }

  const remember = (kind, token, flaky) => {
    const entry = {
      v: 1, testId: name,
      origin: {
        property: 'default', operator: kind, verdict: kind === 'defect' ? 'defect' : 'assertionFailed',
      },
      token, flaky, recordedAt: new Date().toISOString(),
    }
    const old = saved.find((other) => isMine(other) && other.origin.operator === kind)
    let keepsOld = false
    if (old && !flaky && !replayed.has(kind)) {
      keepsOld = !isSimpler(decodeToken(owner, token).atoms, decodeToken(owner, old.token).atoms)
    }
    return store.save([...saved.filter((other) => other !== old), keepsOld ? old : entry])
  }
  if (failed) {
    const { kind } = failed.found.failure
    const again = await run({ tape: failed.found.atoms })
    if (again.failure?.kind !== kind) {
      const token = encodeToken(owner, failed.seed, failed.found)
      remember(kind, token, true)
      throw report('FlakyFailure (it did not fail again)', failed.found, token)
    }
    const { best, trials } = await shrink(again, (atoms) => run({ tape: atoms }), profile)
    const token = encodeToken(owner, failed.seed, best)
    const path = remember(kind, token, false)
    throw report(`failed after ${runs} runs`, best, token, [
      `\n  shrunk: from ${failed.found.atoms.length} to ${best.atoms.length} choices in ${trials} runs`,
      path ? `\n  saved:  ${path}` : '',
    ].join(''))
  }

  const results = shares(runs)
  if (stats) {
    for (const { label, hits: seen } of results) say(`${name}: ${label} in ${seen} of ${runs} runs`)
  }
  const unmet = results.filter(({ status }) => status !== 'met')
  if (unmet.length > 0) {
    const text = unmet.map(({ label, percent, hits: seen, status }) => (
      `${label} in ${((seen / runs) * 100).toFixed(1)}% of runs, needs ${percent}% (${seen ? status : 'never hit'})`
    ))
    throw new PropertyError('InsufficientCoverage', `${text.join('; ')} after ${runs} runs (PBT_SEED=${seed})`)
  }
  // Everything that failed before passes now.
  if (replayed.size > 0) store.save(saved.filter((entry) => !isMine(entry)))
  return { runs, hits }
}

function settingsFrom(env) {
  const seed = env.PBT_SEED ? BigInt(env.PBT_SEED) : randomBytes(8).readBigUInt64BE()
  assert.ok(seed >= 0n && seed <= U64, 'PBT_SEED is a number of 64 bits')
  const base = PROFILES[env.PBT_PROFILE || 'pr']
  assert.ok(base || env.PBT_REPLAY, `PBT_PROFILE is one of ${Object.keys(PROFILES).join(', ')}`)
  const profile = { ...(base ?? PROFILES.pr) }
  if (env.PBT_MAX_RUNS) {
    profile.runs = Number(env.PBT_MAX_RUNS)
    assert.ok(Number.isSafeInteger(profile.runs) && profile.runs > 0, 'PBT_MAX_RUNS is a positive number')
  }
  const folder = env.PBT_FAILURE_DIR?.trim() || join(ROOT, '.tear-failures')
  return {
    seed,
    replay: env.PBT_REPLAY || undefined,
    profile,
    folder: folder.toLowerCase() === 'none' ? undefined : folder,
    stats: env.PBT_STATS === '1' || env.PBT_STATS === 'true',
  }
}

// ---------------------------------------------------------------------------------------------
// orders

/** What a client or a test can do next, and how likely it is. All writes set the same position. */
const STEPS = {
  Write: 3,
  /** Sends a write without its body. */
  BeginWrite: 1,
  /** Sends the body of the oldest write that began. */
  EndWrite: 1,
  /** The client of the oldest write goes away: one that is held, or one that began. */
  Leave: 1,
  OpenStalledVideo: 1,
  Hold: 2,
  FailOnce: 1,
  Release: 1,
  ClearFaults: 1,
  Reset: 2,
}

/** A world with its open connections, and what the replies so far say about it. */
class Trial {
  fault = undefined
  begun = []
  held = []
  videos = []
  writes = 0
  /** The last write that landed. Released writes land in any order. */
  positions = [0]
  requests = 0
  #opened = []

  constructor(world) {
    this.world = world
  }

  open(request) {
    const wire = new Wire(this.world, request)
    this.#opened.push(wire)
    return wire
  }

  leaveAll() {
    for (const wire of this.#opened) wire.leave()
  }

  async Write() {
    await this.BeginWrite()
    await this.#endWrite(this.begun.pop())
  }

  /** Returns when the emulator waits for the body. */
  async BeginWrite() {
    this.writes += 1
    const body = JSON.stringify({ time: this.writes })
    const wire = this.open(
      `POST /v2/files/${VIDEO}/start-from/set HTTP/1.1\r\nHost: 127.0.0.1\r\n`
        + `Authorization: Bearer ${this.world.token}\r\nContent-Type: application/json\r\n`
        + `Content-Length: ${body.length}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n`,
    )
    assert.equal((await wire.exactly(25)).toString('latin1'), 'HTTP/1.1 100 Continue\r\n\r\n')
    this.begun.push({ wire, body, written: this.writes })
  }

  async EndWrite() {
    const first = this.begun.shift()
    if (first) await this.#endWrite(first)
  }

  async Leave() {
    const first = this.held.length > 0 ? this.held.shift() : this.begun.shift()
    if (!first) return
    first.wire.leave()
    this.requests += 1
    await this.#waitForLog()
  }

  async OpenStalledVideo() {
    await this.world.fault('media.content', { stall_after: 1000 }, { times: 1 })
    const path = this.world.path(this.world.video)
    const wire = this.open(`GET ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
    const head = (await wire.head()).toLowerCase()
    assert.ok(head.includes(`content-length: ${COUNTER.length}\r\n`), head)
    await wire.exactly(1000)
    this.videos.push(wire)
    this.requests += 1
  }

  async Hold() {
    await this.world.fault(SET_POSITION, 'hold')
    this.fault = 'Hold'
  }

  async FailOnce() {
    await this.world.fault(SET_POSITION, { status: 503 }, { times: 1 })
    this.fault = 'FailOnce'
  }

  async Release() {
    const { released } = await this.world.release(SET_POSITION)
    assert.equal(released, this.held.length)
    await this.#expectHeldWritesToLand()
  }

  async ClearFaults() {
    await this.world.control('POST', 'fault/clear')
    this.fault = undefined
    await this.#expectHeldWritesToLand()
  }

  async Reset() {
    await this.#check()
    await this.world.reset()
    for (const { wire } of this.begun.splice(0)) {
      assert.equal(await wire.status(), 503, 'a write that began before the reset')
    }
    for (const { wire } of this.held.splice(0)) {
      assert.equal(await wire.status(), 503, 'a write held before the reset')
    }
    for (const wire of this.videos.splice(0)) {
      assert.equal((await wire.rest()).length, 0, 'a stalled video ends')
    }
    this.fault = undefined
    this.positions = [0]
    this.requests = 0
  }

  async #endWrite({ wire, body, written }) {
    wire.write(body)
    if (this.fault === 'Hold') {
      this.held.push({ wire, written })
      await this.#waitForHeld()
      return
    }
    this.requests += 1
    const { fault } = this
    this.fault = undefined
    if (fault === 'FailOnce') {
      assert.equal(await wire.status(), 503)
    } else {
      assert.equal(await wire.status(), 200)
      this.positions = [written]
    }
  }

  /** The emulator hears a moment later that a client left. */
  #waitForLog() {
    return waitFor('the request in the log', async () => (
      (await this.world.log()).length === this.requests ? true : undefined
    ))
  }

  #waitForHeld() {
    return waitFor('the held write', async () => {
      const waiting = (await this.world.faults()).reduce((sum, fault) => sum + (fault.waiting ?? 0), 0)
      return waiting === this.held.length ? true : undefined
    })
  }

  async #expectHeldWritesToLand() {
    if (this.held.length > 0) this.positions = []
    for (const { wire, written } of this.held.splice(0)) {
      assert.equal(await wire.status(), 200, 'released')
      this.positions.push(written)
      this.requests += 1
    }
  }

  async #check() {
    const position = (await read(this.world, `/v2/files/${VIDEO}/start-from`)).json.start_from
    this.requests += 1
    assert.ok(this.positions.includes(position), `position ${position}`)
    assert.equal((await this.world.log()).length, this.requests)
  }
}

/** Everything that a client or a test can see, without what differs by design. */
async function view(world) {
  // Capture the log before the account reads add entries to it.
  const log = await world.control('GET', 'log')
  const faults = await world.control('GET', 'fault')
  const reads = await Promise.all([
    '/v2/account/info?download_token=1', '/v2/config', '/v2/trash/list',
    ...[0, 101, 102, 103].map((folder) => `/v2/files/list?parent_id=${folder}`),
  ].map(async (path) => (await world.get(path)).json ?? null))
  const parts = [log, faults, ...reads]
  assert.ok(world.token.endsWith('-token'))
  const name = world.token.slice(0, -'-token'.length)
  return JSON.parse(JSON.stringify(parts).replaceAll(world.url, 'URL').replaceAll(name, 'NAME'))
}

/** Runs `body` in a fresh isolated world, then closes it. */
async function withFreshWorld(root, body) {
  const world = await root.world({})
  let result
  try {
    result = await body(world)
  } catch (error) {
    // A dead server can also reject close. Keep the failure that caused the replay.
    await world.control('POST', 'close').catch(() => {})
    throw error
  }
  await world.control('POST', 'close')
  // Trials inspect their own request logs. Retaining the process transcript across
  // thousands of trials would exhaust the harness's bounded output buffer.
  root.emulator.stdout = ''
  return result
}

test('orders::cleanup_preserves_the_original_failure', async () => {
  const root = { world: async () => ({ control: async () => { throw new Error('close failed') } }) }
  await assert.rejects(withFreshWorld(root, async () => assert.fail('trial failed')), /trial failed/)
  await assert.rejects(withFreshWorld(root, async () => {}), /close failed/)
})

test('orders::any_order_of_events_ends_in_a_new_world', async (t) => {
  const settings = settingsFrom(process.env)
  // One emulator process serves every trial, each in a fresh isolated world.
  const emulator = await start(t)
  const fresh = await withFreshWorld(emulator, view)
  await checkProperty({
    name: 'orders::any_order_of_events_ends_in_a_new_world',
    file: 'tests/contracts/updates.test.mjs',
    // Tear includes the original test path in the identity of saved schedules.
    identityFile: 'crates/putemu/tests/api/orders.rs',
    draw: listOf(STEPS, 1, 12),
    cover: { began: 10, held: 3, video: 10 },
    parallel: 4,
    settings,
    say: (text) => t.diagnostic(text),
    body: (steps, collect) => withFreshWorld(emulator, async (world) => {
      const trial = new Trial(world)
      try {
        for (const step of [...steps, 'Reset']) {
          if (step === 'Reset') {
            if (trial.begun.length > 0) collect('began')
            if (trial.held.length > 0) collect('held')
            if (trial.videos.length > 0) collect('video')
          }
          await trial[step]()
        }
        assert.deepEqual(await view(world), fresh)
      } finally {
        trial.leaveAll()
      }
    }),
  })
})

// ---------------------------------------------------------------------------------------------
// The property checker itself, without an emulator. The expected values come from Tear 0.4.0.

const example = {
  name: 'example', file: 'example.test.mjs', draw: listOf(STEPS, 1, 12), say() {},
}
const quick = (more = {}) => ({ seed: 7n, profile: PROFILES.pr, ...more })
/** Fails when a reset comes at some time after a hold. */
const holdThenReset = async (steps) => {
  const hold = steps.indexOf('Hold')
  assert.ok(hold < 0 || !steps.includes('Reset', hold), 'a reset after a hold')
}

test('property::a_failure_shrinks_and_replays', async () => {
  const property = { ...example, body: holdThenReset }
  const failure = await checkProperty({ ...property, settings: quick() }).catch((error) => error)
  assert.deepEqual(failure.value, ['Hold', 'Reset'])
  assert.match(failure.message, /PBT_SEED=7\n/)

  const settings = quick({ replay: failure.token })
  const replayed = await checkProperty({ ...property, settings }).catch((error) => error)
  assert.equal(replayed.label, 'replayed')
  assert.deepEqual(replayed.value, ['Hold', 'Reset'])
  assert.equal(replayed.token, failure.token)
  assert.equal((await checkProperty({ ...property, body: async () => {}, settings })).runs, 1)

  await assert.rejects(checkProperty({ ...property, name: 'other', settings }), /this token belongs to 'example'/)
  const cutOff = quick({ replay: failure.token.slice(0, -3) })
  await assert.rejects(checkProperty({ ...property, settings: cutOff }), /cut off or damaged/)
  const draw = listOf({ ...STEPS, More: 1 }, 1, 12)
  await assert.rejects(checkProperty({ ...property, draw, settings }), /doesn't match this property/)
})

test('property::parallel_runs_keep_the_first_drawn_failure_and_replay_token', async () => {
  const fail = async () => assert.fail('deliberate failure')
  const property = { ...example, settings: quick(), body: fail }
  const serial = await checkProperty(property).catch((error) => error)
  let calls = 0
  const finished = []
  const body = async () => {
    const index = calls++
    if (index === 0) await new Promise((resolve) => setImmediate(resolve))
    finished.push(index)
    await fail()
  }
  const concurrent = await checkProperty({ ...property, parallel: 4, body }).catch((error) => error)
  assert.deepEqual(finished.slice(0, 4), [1, 2, 3, 0])
  assert.ok(serial.token)
  assert.equal(concurrent.token, serial.token)
})

test('property::a_label_that_is_too_rare_fails', async () => {
  const body = async (steps, collect) => {
    collect('any')
    if (steps.length === 12 && steps.every((step) => step === 'Leave')) collect('rare')
  }
  const settings = quick()
  await assert.rejects(
    checkProperty({ ...example, body, cover: { any: 90, rare: 10 }, settings }),
    { label: 'InsufficientCoverage', message: /rare in 0\.0% of runs, needs 10% \(never hit\)/ },
  )
  // 100 runs are too few to be certain, so there are 100 more.
  assert.deepEqual(await checkProperty({ ...example, body, cover: { any: 90 }, settings }), {
    runs: 200, hits: { any: 200 },
  })
})

test('property::a_saved_failure_runs_first_until_it_passes', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-property-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  const settings = quick({ folder })
  await assert.rejects(checkProperty({ ...example, body: holdThenReset, settings }))
  assert.deepEqual(readdirSync(folder), ['example.jsonl'])
  const seen = []
  await checkProperty({ ...example, body: async (steps) => seen.push(steps), settings })
  assert.deepEqual(seen[0], ['Hold', 'Reset'])
  assert.equal(seen.length, 101)
  assert.deepEqual(readdirSync(folder), [])
})

test('property::a_failure_that_does_not_come_back_is_flaky', async () => {
  let times = 0
  const body = async () => assert.notEqual(times++, 0, 'only once')
  await assert.rejects(checkProperty({ ...example, body, settings: quick() }), { label: /^FlakyFailure/ })
})
