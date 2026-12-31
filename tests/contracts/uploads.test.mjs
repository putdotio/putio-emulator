// Uploads, resumable uploads and transfers.

import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { readFileSync } from 'node:fs'
import net from 'node:net'
import { afterEach, test } from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'
import { crc32 } from 'node:zlib'

import { bearer, DEADLINE, start, waitFor } from './harness.mjs'

const MB = 1024 * 1024
const FILMS = 101
const VIDEO = readFileSync(new URL('../../assets/counter.mp4', import.meta.url))

/** Bytes with a pattern, so a lost or moved piece shows. */
function pattern(length) {
  const bytes = Buffer.alloc(length)
  for (let place = 0; place < length; place += 1) bytes[place] = Math.floor((place * 7) / 5)
  return bytes
}

/** A buffer in a failed `deepEqual` prints all of its bytes. This says only where they differ. */
function sameBytes(found, expected) {
  const wanted = Buffer.from(expected)
  assert.equal(found.length, wanted.length, 'the number of bytes')
  if (!found.equals(wanted)) assert.fail(`byte ${found.findIndex((byte, at) => byte !== wanted[at])} is wrong`)
}

// Fields that have to be whole numbers in the text of a reply too. `JSON.parse` hides `50.0`.
const WHOLE = new Set([
  'id', 'user_id', 'file_id', 'parent_id', 'save_parent_id', 'size', 'transfer_size',
  'percent_done', 'completion_percent', 'count', 'total', 'times', 'acted',
])

function parse(bytes) {
  return JSON.parse(bytes.toString(), (key, value, { source }) => {
    if (WHOLE.has(key) && typeof value === 'number') assert.match(source, /^-?\d+$/, key)
    return value
  })
}

const answer = ({ status, bytes, json }) => ({ status, body: json === undefined ? null : parse(bytes) })

const get = async (world, path) => answer(await world.get(path, null))
const post = async (world, path, body) => answer(await world.post(path, body))
/** Asks as the account that is signed in from the start, with its token in the address. */
const read = (world, path) =>
  get(world, `${path}${path.includes('?') ? '&' : '?'}oauth_token=${world.token}`)
const at = (world, time) => world.at(`2030-01-01T${time}Z`)
const setFault = (world, operation, effect) =>
  world.control('POST', 'fault', { operation, effect, times: 1 })

function isError(reply, status, type) {
  assert.deepEqual([reply.status, reply.body?.error_type], [status, type])
}

async function posts(world, path, body, status = 200) {
  const reply = await post(world, path, body)
  assert.equal(reply.status, status, `${path}: ${JSON.stringify(reply.body)}`)
  return reply.body
}

async function names(world, folder) {
  return (await read(world, `/v2/files/list?parent_id=${folder}`)).body.files.map(({ name }) => name)
}

/** Opens a link like a browser: only the token in the link, and redirects inside this world. */
async function follow(world, link) {
  let reply
  let path = world.path(link)
  for (let count = 0; count < 10; count += 1) {
    reply = await world.get(path, null)
    if (reply.status < 300 || reply.status > 399) break
    path = world.path(reply.headers.location)
  }
  assert.equal(reply.status, 200)
  return reply
}

const download = async (world, id) =>
  (await follow(world, `/v2/files/${id}/download?oauth_token=${world.token}`)).bytes

async function downloadToken(world) {
  const token = (await read(world, '/v2/account/info?download_token=1')).body.info.download_token
  assert.equal(typeof token, 'string')
  assert.notEqual(token, world.token)
  return token
}

async function latestEvent(world) {
  const { status, body } = await read(world, '/v2/events/list?per_page=1')
  assert.equal(status, 200)
  return body.events[0]
}

async function downloadTorrent(world, event) {
  const token = await downloadToken(world)
  assert.equal(event.source, `${world.url}/v2/events/${event.id}/torrent?oauth_token=${token}`)
  return (await follow(world, event.source)).bytes
}

/** The command line of the same binary, against the emulator that already runs. */
function run(world, args) {
  const { folder } = world.emulator
  const env = { HOME: folder, XDG_CACHE_HOME: `${folder}/cache`, TMPDIR: folder }
  const all = ['--json', '--port', String(world.port), ...args]
  return new Promise((resolve, reject) => {
    execFile(process.env.PUTILATOR || process.env.PUTEMU, all, { cwd: folder, env, timeout: DEADLINE },
      (error, stdout, stderr) => (error ? reject(new Error(`${error.message}\n${stderr}`)) : resolve(stdout)))
  })
}

const cliLog = async (world, ...args) =>
  (await run(world, ['log', ...args])).split('\n').filter(Boolean).map((line) => parse(line))

/** Everything that a client or a test can see, without what differs by design. */
async function view(world) {
  const ask = async (path, token) => (await world.get(path, token)).json ?? null
  const parts = [
    await ask('/_putemu/log', world.secret),
    await ask('/_putemu/fault', world.secret),
  ]
  for (const path of ['/v2/account/info?download_token=1', '/v2/config', '/v2/trash/list']) {
    parts.push(await ask(path, world.token))
  }
  for (const folder of [0, 101, 102, 103]) {
    parts.push(await ask(`/v2/files/list?parent_id=${folder}`, world.token))
  }
  assert.ok(world.token.endsWith('-token'))
  const name = world.token.slice(0, -'-token'.length)
  return JSON.stringify(parts).replaceAll(world.url, 'URL').replaceAll(name, 'NAME')
}

const sockets = new Set()
afterEach(() => {
  for (const socket of sockets) socket.destroy()
  sockets.clear()
})

/** A raw connection, for a request that stops in the middle. A silent connection is a failure. */
class Raw {
  #socket
  #chunks = []
  #error
  #ended

  constructor(port) {
    // Half open, so the end of a reply does not cut off what the test still sends.
    this.#socket = net.connect({ host: '127.0.0.1', port, noDelay: true, allowHalfOpen: true })
    sockets.add(this.#socket)
    this.#socket.setTimeout(DEADLINE, () => this.#socket.destroy(new Error('a silent connection')))
    this.#socket.on('data', (chunk) => this.#chunks.push(chunk))
    this.#socket.on('error', (error) => { this.#error = error })
    this.#ended = new Promise((resolve) => {
      this.#socket.once('end', resolve)
      this.#socket.once('close', resolve)
    })
  }

  /** Returns when the system has all bytes. */
  write(bytes) {
    return new Promise((resolve, reject) => {
      this.#socket.write(bytes, (error) => (error ? reject(error) : resolve()))
    })
  }

  /** The same when the server may already be gone. What it answered tells why. */
  async tryWrite(bytes) {
    await this.write(bytes).catch(() => {})
  }

  /** Reads until the server ends the connection. */
  async rest() {
    await this.#ended
    this.close()
    if (this.#error && !['ECONNRESET', 'EPIPE'].includes(this.#error.code)) throw this.#error
    return Buffer.concat(this.#chunks)
  }

  async reply(method = 'POST') {
    const all = await this.rest()
    const end = all.indexOf('\r\n\r\n')
    assert.ok(end > 0, `no whole reply: ${this.#error ?? all.length}`)
    const [first, ...lines] = all.toString('latin1', 0, end).split('\r\n')
    const headers = Object.fromEntries(lines.map((line) => {
      const colon = line.indexOf(':')
      return [line.slice(0, colon).toLowerCase(), line.slice(colon + 1).trim()]
    }))
    const bytes = all.subarray(end + 4)
    if (method !== 'HEAD' && headers['content-length'] !== undefined) {
      assert.equal(bytes.length, Number(headers['content-length']), 'the length of the reply')
    }
    return { status: Number(first.split(' ')[1]), headers, bytes }
  }

  close() {
    this.#socket.destroy()
    sockets.delete(this.#socket)
  }
}

async function open(world, request) {
  const raw = new Raw(world.port)
  await raw.write(request)
  return raw
}

/** The entry of a request that got no reply. */
async function waitForLeft(world, operation) {
  const entry = await waitFor('an entry without a status', async () =>
    (await world.log()).find((one) => one.status === null))
  assert.equal(entry.operation, operation)
  return entry
}

const waitForHeld = (world) => waitFor('a held request', async () =>
  ((await world.faults())[0]?.waiting === 1 ? true : undefined))

// Uploads

/** The form that the CLI sends: the file comes first. */
function form(name, parent, content) {
  const part = '--x\r\ncontent-disposition: form-data; name='
  return Buffer.concat([
    Buffer.from(`${part}"file"; filename="blob"\r\n\r\n`),
    Buffer.from(content),
    Buffer.from(`\r\n${part}"filename"\r\n\r\n${name}\r\n${part}"parent_id"\r\n\r\n${parent}\r\n--x--\r\n`),
  ])
}

const beginForm = (world, token, length) => open(world,
  'POST /v2/files/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n'
  + `Authorization: Bearer ${token}\r\nContent-Length: ${length}\r\n`
  + 'Content-Type: multipart/form-data; boundary=x\r\n\r\n')

async function sendForm(world, body, token = world.token) {
  const raw = await beginForm(world, token, body.length)
  await raw.write(body)
  const { status, bytes } = await raw.reply()
  return { status, body: parse(bytes) }
}

const upload = (world, name, content) => sendForm(world, form(name, FILMS, content))

test('uploads::a_guest_can_choose_the_original_upload_or_its_mp4_copy', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const original = 'uploaded video'
  const { id } = (await upload(world, 'Tide.mkv', original)).body.file
  const share = await posts(world, `/v2/public_share/${id}`, {})
  const { token } = share.public_share
  await posts(world, `/v2/files/${id}/mp4`, {})
  await at(world, '10:00:12')
  const list = '/v2/public_share/files/list'
  const { parent } = (await get(world,
    `${list}?oauth_token=${token}&stream_url_parent=1&mp4_status_parent=1`)).body
  sameBytes((await follow(world, parent.stream_url)).bytes, original)
  const copy = await follow(world, parent.mp4_stream_url)
  assert.equal(copy.headers['content-type'], 'video/mp4')
  sameBytes(copy.bytes, VIDEO)
})

test('uploads::same_named_torrents_keep_their_own_bytes_in_history', async (t) => {
  const first = await start(t)
  // The first upload gets event 2. File 2 has lost its content.
  const world = await first.world({
    situation: {
      files: [{ id: FILMS, name: 'Films', files: [] }, { id: 2, name: 'Lost.mp4' }],
      lost_files: [2],
    },
  })
  await at(world, '10:00:00')
  const uploads = [Buffer.from('abc\0\xff', 'latin1'), Buffer.from('abc\0\xfe', 'latin1')]
  const transfers = []
  for (const bytes of uploads) {
    const { status, body } = await upload(world, 'Tide.torrent', bytes)
    assert.equal(status, 200)
    transfers.push(body.transfer.id)
  }
  const link = 'https://example.com/Tide.torrent'
  await posts(world, '/v2/transfers/add', { url: link })
  await at(world, '10:00:14')
  const files = []
  for (const id of transfers) files.push((await read(world, `/v2/transfers/${id}`)).body.transfer.file_id)
  assert.notEqual(files[0], files[1])
  await posts(world, '/v2/transfers/clean', {})
  await posts(world, '/v2/files/delete?skip_trash=1', { file_ids: String(files[0]) })
  assert.equal((await read(world, `/v2/files/${files[0]}`)).status, 404)
  const { events } = (await read(world, '/v2/events/list')).body
  assert.equal(events.length, 4)
  assert.equal(events[0].source, link)
  for (const [place, file] of files.entries()) {
    const event = events.find((one) => one.file_id === file)
    assert.ok(event, `file ${file} has an event`)
    const path = `/v2/events/${event.id}/torrent`
    const reply = await world.get(path)
    assert.equal(reply.status, 200)
    assert.equal(reply.headers['content-type'], 'application/x-bittorrent')
    assert.equal(reply.headers['content-disposition'], 'inline; filename="Tide.torrent"')
    sameBytes(reply.bytes, uploads[place])
    await posts(world, `/v2/events/delete/${event.id}`, {})
    isError(await read(world, path), 404, 'NotFound')
  }
  for (const event of [events[0], events[3]]) {
    isError(await read(world, `/v2/events/${event.id}/torrent`), 404, 'NotFound')
  }
})

test('uploads::an_expired_torrent_link_can_be_replaced_from_history', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const content = 'tide'
  assert.equal((await upload(world, 'Tide.TORRENT', content)).status, 200)
  await at(world, '10:00:14')
  const event = await latestEvent(world)
  assert.equal(event.transfer_name, 'Tide.TORRENT')
  const path = `/v2/events/${event.id}/torrent`
  const guest = (await post(world, '/v2/public_share/101', {})).body.public_share.token
  assert.equal(typeof guest, 'string')
  isError(await get(world, `${path}?oauth_token=${guest}`), 401, 'invalid_scope')
  assert.ok(event.source.startsWith(world.url))
  const old = event.source.slice(world.url.length)
  assert.equal((await get(world, old)).status, 200)
  await world.control('POST', 'links/expire')
  for (const link of [path, old]) isError(await get(world, link), 401, 'Unauthorized')
  const fresh = await latestEvent(world)
  assert.equal(fresh.id, event.id)
  sameBytes(await downloadTorrent(world, fresh), content)
  for (const token of [world.token, await downloadToken(world)]) {
    assert.equal((await world.get(path, token)).status, 200)
  }
  assert.deepEqual(await cliLog(world, '--unknown'), [])
})

test('uploads::a_large_file_comes_back_unchanged', async (t) => {
  const world = await start(t)
  const content = pattern(5 * MB + 3)
  const { status, body } = await upload(world, 'Tide.bin', content)
  assert.equal(status, 200, JSON.stringify(body))
  const { file } = body
  assert.deepEqual([file.name, file.parent_id, file.size, file.file_type],
    ['Tide.bin', FILMS, content.length, 'FILE'])
  assert.equal(file.crc32, crc32(content).toString(16).padStart(8, '0'))
  sameBytes(await download(world, file.id), content)
  const [entry] = await cliLog(world)
  assert.equal(entry.operation, 'files.upload')
  assert.deepEqual([entry.status, entry.unknown], [200, false])
})

test('uploads::only_the_sample_video_has_a_stream', async (t) => {
  const world = await start(t)
  for (const [content, status] of [[VIDEO, 200], [pattern(1000), 501]]) {
    const { id } = (await upload(world, 'New.mp4', content)).body.file
    sameBytes(await download(world, id), content)
    assert.equal((await read(world, `/v2/files/${id}/hls/media.m3u8`)).status, status)
    const { file } = (await read(world, `/v2/files/${id}?video_metadata=1`)).body
    assert.equal((file.video_metadata ?? null) === null, status === 501)
  }
})

test('uploads::an_upload_that_the_client_leaves_keeps_nothing', async (t) => {
  const world = await start(t)
  const before = await names(world, FILMS)
  const body = form('Left.bin', FILMS, pattern(40 * MB))
  // Two of them together would be too large.
  for (let count = 0; count < 2; count += 1) {
    await world.reset()
    const raw = await beginForm(world, world.token, body.length)
    await raw.write(body.subarray(0, 39 * MB))
    raw.close()
    await waitForLeft(world, 'files.upload')
    assert.deepEqual(await names(world, FILMS), before)
    const sent = await upload(world, 'Kept.bin', body.subarray(0, 40 * MB))
    assert.equal(sent.status, 200, JSON.stringify(sent.body))
  }
})

test('uploads::a_request_that_waits_gets_an_entry_when_its_client_leaves', async (t) => {
  const world = await start(t)
  await world.fault('files.next', 'hold')
  const path = `/v2/files/1003/next-file?oauth_token=${world.token}`
  const held = await open(world, `GET ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
  await waitForHeld(world)
  held.close()
  const entry = await waitForLeft(world, 'files.next')
  assert.deepEqual([entry.file, entry.unknown], [1003, false])
  // A failed command rejects.
  await run(world, ['log'])
})

test('uploads::uploads_have_a_limit_until_a_file_or_the_world_goes', async (t) => {
  const world = await start(t)
  const content = pattern(40 * MB)
  const { id } = (await upload(world, 'One.bin', content)).body.file
  const isFull = async () => {
    isError(await upload(world, 'More.bin', content), 413, 'PUTEMU_TOO_LARGE')
    assert.ok(!(await names(world, FILMS)).includes('More.bin'))
  }
  await isFull()
  const ids = { file_ids: String(id) }
  await posts(world, '/v2/files/delete', ids)
  await isFull()
  await posts(world, '/v2/trash/delete', ids)
  assert.equal((await upload(world, 'Two.bin', content)).status, 200)
  await isFull()
  await world.reset()
  assert.equal((await upload(world, 'Two.bin', content)).status, 200)
})

test('uploads::a_reset_ends_an_upload_on_its_way', async (t) => {
  const world = await start(t)
  const fresh = await view(world)
  const body = form('Late.bin', FILMS, pattern(2 * MB))
  const raw = await beginForm(world, world.token, body.length)
  await raw.write(body.subarray(0, MB))
  await world.reset()
  await raw.tryWrite(body.subarray(MB))
  const reply = String(await raw.rest())
  assert.ok(reply === '' || reply.includes('PUTEMU_RESET'), reply)
  assert.equal(await view(world), fresh)
})

test('uploads::a_fault_stops_an_upload_after_some_bytes', async (t) => {
  const world = await start(t)
  const stop = (place) => setFault(world, 'files.upload', { stop_upload_after: place })
  const content = pattern(3 * MB)
  const body = form('Cut.bin', FILMS, content)
  const whole = body.length
  for (const place of [0, 1000, 2 * MB, whole - 1]) {
    await stop(place)
    const raw = await beginForm(world, world.token, whole)
    // The end of the form comes first, and the end of the request later.
    await raw.tryWrite(body.subarray(0, whole - 2))
    await sleep(50)
    await raw.tryWrite(body.subarray(whole - 2))
    assert.equal(String(await raw.rest()), '', `stopped after ${place}`)
    await waitForLeft(world, 'files.upload')
    assert.ok(!(await names(world, FILMS)).includes('Cut.bin'))
  }
  await stop(4 * MB)
  assert.equal((await upload(world, 'Cut.bin', content)).status, 200)
  const [fault] = await world.faults()
  assert.deepEqual([fault.times, fault.acted], [1, 0])

  const wrong = { operation: 'files.list', effect: { stop_upload_after: 1 } }
  const reply = await world.send('POST', '/_putemu/fault', { headers: bearer(world.secret), body: wrong })
  assert.equal(reply.status, 400)
})

test('uploads::a_form_that_never_begins_has_a_limit', async (t) => {
  const world = await start(t)
  isError(await sendForm(world, Buffer.alloc(70 * MB)), 413, 'PUTEMU_TOO_LARGE')
})

test('uploads::a_refused_upload_hears_why', async (t) => {
  const world = await start(t, ['--record'])
  const content = pattern(8 * MB)
  assert.equal((await sendForm(world, form('No.bin', FILMS, content), 'nope')).status, 401)

  await setFault(world, 'files.upload', { status: 503 })
  assert.equal((await upload(world, 'No.bin', content)).status, 503)

  assert.equal((await sendForm(world, form('No.bin', 1001, 'x'))).body.error_type, 'NotFolder')
  assert.ok(!(await names(world, FILMS)).includes('No.bin'))

  const records = (await world.records()).filter(({ path }) => path === '/v2/files/upload')
  assert.equal(records.length, 3)
  for (const record of records) {
    assert.ok(record.body_missing.includes('no copy of an upload'), JSON.stringify(record))
  }
})

test('uploads::a_new_name_does_not_change_the_type', async (t) => {
  const world = await start(t)
  const rename = (id, name) => posts(world, '/v2/files/rename', { file_id: id, name })
  await rename(1001, 'Northbound.txt')
  assert.equal((await read(world, '/v2/files/1001')).body.file.content_type, 'video/mp4')

  const video = (await upload(world, 'Notes.mp4', VIDEO)).body.file.id
  const notes = (await upload(world, 'Notes.bin', 'notes')).body.file.id
  await rename(notes, 'Notes.srt')
  assert.deepEqual((await read(world, `/v2/files/${video}/subtitles`)).body.subtitles, [])
})

test('uploads::a_form_without_a_file_makes_none', async (t) => {
  const world = await start(t)
  const before = await names(world, FILMS)
  const body = '--x\r\ncontent-disposition: form-data; name="filename"\r\n\r\nNo.bin\r\n--x--\r\n'
  assert.equal((await sendForm(world, Buffer.from(body))).status, 400)
  assert.deepEqual(await names(world, FILMS), before)
})

// Resumable uploads

const NAME = btoa('Tide.bin')
const TORRENT = btoa('Tide.torrent')
const FILMS_64 = btoa(String(FILMS))
const PART = 'application/offset+octet-stream'

/** The path of an upload. Its address has to stay in this world. */
function pathOf(world, address) {
  assert.ok(address.startsWith(`${world.url}/`), address)
  return address.slice(world.url.length)
}

/** One request of a `tus` client. All of its body has to go out, also when the answer is no. */
async function tus(world, method, address, headers = {}, body = '') {
  const lines = Object.entries({
    host: `127.0.0.1:${world.port}`,
    connection: 'close',
    authorization: `token ${world.token}`,
    origin: 'http://localhost:3000',
    'tus-resumable': '1.0.0',
    ...(method === 'HEAD' ? {} : { 'content-length': body.length }),
    ...headers,
  }).map(([name, value]) => `${name}: ${value}\r\n`)
  const raw = await open(world, `${method} ${pathOf(world, address)} HTTP/1.1\r\n${lines.join('')}\r\n`)
  if (body.length > 0) await raw.write(body)
  const reply = await raw.reply(method)
  return { status: reply.status, header: (name) => reply.headers[name] ?? '' }
}

const create = (world, name, parent, length) => tus(world, 'POST', `${world.url}/files/`, {
  'upload-length': length,
  'upload-metadata': `callback_url ,name ${name},parent_id ${parent},type `,
})

async function begin(world, length) {
  const created = await create(world, NAME, FILMS_64, length)
  assert.equal(created.status, 201)
  return created.header('location')
}

const patch = (world, address, offset, bytes) =>
  tus(world, 'PATCH', address, { 'upload-offset': offset, 'content-type': PART }, bytes)
const head = (world, address) => tus(world, 'HEAD', address)

/** Starts a `PATCH` from the first byte and sends only some of it. */
async function patchSome(world, address, content, sent) {
  const raw = await open(world,
    `PATCH ${pathOf(world, address)} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n`
    + `Authorization: token ${world.token}\r\nUpload-Offset: 0\r\nContent-Length: ${content.length}\r\n`
    + `Content-Type: ${PART}\r\n\r\n`)
  await raw.tryWrite(content.subarray(0, sent))
  return raw
}

/** Sends one chunk, but not the end of the request. */
const patchWithoutEnd = (world, address, bytes, { offset = 0, end = '' } = {}) => open(world,
  `PATCH ${pathOf(world, address)} HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n`
  + `Authorization: token ${world.token}\r\nUpload-Offset: ${offset}\r\nConnection: close\r\n`
  + `Content-Type: ${PART}\r\n\r\n${bytes.length.toString(16)}\r\n${bytes}\r\n${end}`)
const LAST_CHUNK = '0\r\n\r\n'

async function offsetOf(world, address) {
  const reply = await head(world, address)
  assert.equal(reply.status, 200)
  assert.match(reply.header('upload-offset'), /^\d+$/)
  return Number(reply.header('upload-offset'))
}

async function hasContent(world, id, content) {
  assert.match(id, /^\d+$/)
  const { file } = (await read(world, `/v2/files/${id}`)).body
  assert.deepEqual([file.name, file.parent_id], ['Tide.bin', FILMS])
  sameBytes(await download(world, file.id), content)
}

/** Uploads a torrent file and returns the ID of its transfer. */
async function addTorrent(world, bytes) {
  const created = await create(world, TORRENT, FILMS_64, bytes.length)
  assert.equal(created.status, 201)
  const done = await patch(world, created.header('location'), 0, bytes)
  assert.equal(done.status, 204)
  assert.equal(done.header('putio-file-id'), '')
  assert.match(done.header('putio-transfer-id'), /^\d+$/)
  return done.header('putio-transfer-id')
}

/** Checks how many bytes the world keeps. An upload that only names its length takes no room. */
async function isStored(world, bytes) {
  const room = 64 * MB - bytes
  const answers = []
  for (const length of [room, room + 1]) {
    answers.push((await create(world, NAME, FILMS_64, length)).status)
  }
  assert.deepEqual(answers, [201, 413], `not ${bytes} bytes`)
}

const ABC = Buffer.from('abc')
const CDE = Buffer.from('\0\xffcde', 'latin1')

test('tus::an_upload_goes_on_after_a_fault_stopped_it', async (t) => {
  const world = await start(t)
  const content = pattern(5 * MB + 3)
  const address = await begin(world, content.length)
  await setFault(world, 'uploads.append', { stop_upload_after: 2 * MB })
  const stopped = await patchSome(world, address, content, content.length)
  assert.equal(String(await stopped.rest()), '')
  assert.equal(await offsetOf(world, address), 2 * MB)

  const done = await patch(world, address, 2 * MB, content.subarray(2 * MB))
  const length = String(content.length)
  assert.deepEqual([done.status, done.header('upload-offset')], [204, length])
  const id = done.header('putio-file-id')
  await hasContent(world, id, content)

  const last = await head(world, address)
  assert.equal(last.header('upload-length'), length)
  assert.equal(last.header('putio-file-id'), id)
  assert.equal((await patch(world, address, content.length, 'x')).status, 413)
})

test('tus::a_lost_final_reply_leaves_one_complete_file_before_the_offset_check', async (t) => {
  const world = await start(t)
  const content = Buffer.from('abc\0\xffde', 'latin1')
  const address = await begin(world, content.length)
  const before = await names(world, FILMS)
  await setFault(world, 'uploads.append', 'lose_reply')
  const sent = await patchSome(world, address, content, content.length)
  assert.equal(String(await sent.rest()), '')

  const { files } = (await read(world, `/v2/files/list?parent_id=${FILMS}`)).body
  assert.equal(files.length, before.length + 1)
  const file = files.find(({ name }) => name === 'Tide.bin')
  assert.equal(file.size, content.length)
  const id = String(file.id)

  const last = await head(world, address)
  assert.equal(last.status, 200)
  assert.equal(last.header('upload-offset'), String(content.length))
  assert.equal(last.header('putio-file-id'), id)
  assert.equal((await patch(world, address, 0, content)).status, 409)
  const done = await patch(world, address, content.length, '')
  assert.equal(done.status, 204)
  assert.equal(done.header('putio-file-id'), id)
  assert.equal((await names(world, FILMS)).length, before.length + 1)
  await hasContent(world, id, content)
})

test('tus::only_the_last_connection_can_add_bytes', async (t) => {
  const world = await start(t)
  const content = pattern(5 * MB + 3)
  const address = await begin(world, content.length)
  // The question can overtake the first bytes.
  const running = await waitFor('an offset', async () => {
    const old = await patchSome(world, address, content, MB)
    const place = await offsetOf(world, address)
    if (place > 0) return { old, place }
    old.close()
    return undefined
  })
  const { old } = running
  let { place } = running
  assert.ok(place <= MB)
  assert.equal((await patch(world, address, place + 1, 'x')).status, 409)
  await old.tryWrite(content.subarray(MB))
  const reply = String(await old.rest())
  assert.ok(reply.startsWith('HTTP/1.1 409'), reply)
  assert.equal(await offsetOf(world, address), place)

  while (place < content.length) {
    const end = Math.min(content.length, place + 2 * MB)
    const sent = await patch(world, address, place, content.subarray(place, end))
    assert.equal(sent.status, 204)
    place = Number(sent.header('upload-offset'))
    assert.deepEqual([place, sent.header('putio-file-id') === ''], [end, end < content.length])
  }
  await hasContent(world, (await head(world, address)).header('putio-file-id'), content)
})

test('tus::refuses_what_does_not_fit', async (t) => {
  const world = await start(t)
  const address = await begin(world, 3)
  assert.equal((await patch(world, address, 1, 'xx')).status, 409)
  assert.equal((await patch(world, address, 0, 'long')).status, 413)
  assert.equal(await offsetOf(world, address), 0)
  const text = { 'upload-offset': 0, 'content-type': 'text/plain' }
  assert.equal((await tus(world, 'PATCH', address, text, 'abc')).status, 501)
  const wrong = `${world.url}/files/99`
  assert.equal((await patch(world, wrong, 0, 'x')).status, 404)
  assert.equal((await head(world, wrong)).status, 404)
  // A video and a folder that does not exist.
  assert.equal((await create(world, NAME, btoa('1001'), 1)).status, 400)
  assert.equal((await create(world, NAME, btoa('999'), 1)).status, 404)
  await world.reset()
  assert.equal((await head(world, address)).status, 404)
})

test('tus::an_empty_file_needs_no_bytes', async (t) => {
  const world = await start(t)
  const created = await create(world, NAME, FILMS_64, 0)
  await hasContent(world, created.header('putio-file-id'), '')
  const exposed = created.header('access-control-expose-headers')
  for (const name of ['Location', 'Putio-File-Id', 'Upload-Offset', 'Upload-Length']) {
    assert.ok(exposed.includes(name), exposed)
  }
})

test('tus::a_torrent_file_starts_a_transfer', async (t) => {
  const world = await (await start(t)).world({})
  await at(world, '10:00:00')
  const original = Buffer.from('d\0\xff\r\ne', 'latin1')
  const id = await addTorrent(world, original)
  const { transfer } = (await read(world, `/v2/transfers/${id}`)).body
  assert.deepEqual([transfer.name, transfer.type, transfer.save_parent_id],
    ['Tide.torrent', 'TORRENT', FILMS])
  await at(world, '10:00:14')
  const event = await latestEvent(world)
  assert.equal(event.transfer_name, 'Tide.torrent')
  sameBytes(await downloadTorrent(world, event), original)
})

test('tus::torrent_bytes_count_once_until_the_event_is_removed', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  await isStored(world, 0)
  const first = await addTorrent(world, ABC)
  await at(world, '10:00:01')
  const second = await addTorrent(world, CDE)
  await isStored(world, 8)

  // Only the first transfer has finished.
  await at(world, '10:00:14')
  await isStored(world, 8)
  await at(world, '10:00:15')
  await isStored(world, 8)
  for (const [action, id] of [['clean', first], ['cancel', second]]) {
    await posts(world, `/v2/transfers/${action}`, { transfer_ids: id })
    assert.equal((await read(world, `/v2/transfers/${id}`)).status, 404)
    await isStored(world, 8)
  }
  const newest = await latestEvent(world)
  const older = (await read(world, `/v2/events/list?per_page=1&before=${newest.id}`)).body.events[0]
  sameBytes(await downloadTorrent(world, newest), CDE)
  sameBytes(await downloadTorrent(world, older), ABC)

  await posts(world, `/v2/events/delete/${older.id}`, {})
  await isStored(world, 5)
  sameBytes(await downloadTorrent(world, newest), CDE)
  await posts(world, '/v2/events/delete', {})
  await isStored(world, 0)
})

test('tus::removing_an_active_transfer_frees_its_torrent_bytes', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const id = await addTorrent(world, ABC)
  await isStored(world, 3)
  await posts(world, '/v2/transfers/cancel', { transfer_ids: id })
  await isStored(world, 0)

  await addTorrent(world, ABC)
  await isStored(world, 3)
  await posts(world, '/v2/account/clear', { active_transfers: true })
  await isStored(world, 0)

  await addTorrent(world, ABC)
  await isStored(world, 3)
  const file = await begin(world, 2)
  assert.equal((await patch(world, file, 0, 'xy')).status, 204)
  await isStored(world, 5)
  await world.reset()
  await isStored(world, 0)
})

test('tus::history_keeps_the_torrent_only_if_enabled_at_completion', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const setHistory = (enabled) => posts(world, '/v2/account/settings', { history_enabled: enabled })
  const id = await addTorrent(world, ABC)
  await setHistory(false)
  await isStored(world, 3)
  await at(world, '10:00:14')
  assert.equal((await read(world, `/v2/transfers/${id}`)).body.transfer.status, 'COMPLETED')
  assert.deepEqual((await read(world, '/v2/events/list')).body.events, [])
  await isStored(world, 0)

  await addTorrent(world, ABC)
  await isStored(world, 3)
  await setHistory(true)
  await at(world, '10:00:28')
  await isStored(world, 3)
  sameBytes(await downloadTorrent(world, await latestEvent(world)), ABC)
  await setHistory(false)
  await isStored(world, 0)

  await setHistory(true)
  await addTorrent(world, ABC)
  await at(world, '10:00:42')
  await isStored(world, 3)
  await posts(world, '/v2/account/clear', { history: true })
  await isStored(world, 0)

  await addTorrent(world, ABC)
  await at(world, '10:00:56')
  await isStored(world, 3)
  await world.reset()
  await isStored(world, 0)
})

test('tus::a_wrong_offset_does_not_disturb_an_upload', async (t) => {
  const world = await start(t)
  const content = pattern(5 * MB + 3)
  const address = await begin(world, content.length)
  await setFault(world, 'uploads.append', 'hold')
  // Nobody reads while the fault holds, so this has to fit into the buffers of the system.
  const some = 16 * 1024
  const first = await patchSome(world, address, content, some)
  await waitForHeld(world)
  await world.release('uploads.append')
  for (let count = 0; count < 20; count += 1) {
    assert.equal((await patch(world, address, content.length, 'x')).status, 409)
  }
  await first.write(content.subarray(some))
  const reply = String(await first.rest())
  assert.ok(reply.startsWith('HTTP/1.1 204'), reply)
})

test('tus::an_upload_without_an_end_still_becomes_a_file', async (t) => {
  const world = await start(t)
  const address = await begin(world, 3)
  const last = await waitFor('the last byte', async () => {
    const raw = await patchWithoutEnd(world, address, 'abc')
    const reply = await head(world, address)
    raw.close()
    return reply.header('upload-offset') === '3' ? reply : undefined
  })
  await hasContent(world, last.header('putio-file-id'), 'abc')
})

test('tus::a_request_never_gets_the_result_of_the_one_that_replaced_it', async (t) => {
  const world = await start(t)
  const address = await begin(world, 5)
  const old = await patchWithoutEnd(world, address, 'abc')
  // The offset is wrong until the first bytes are there.
  const fresh = await waitFor('the first bytes', async () => {
    const reply = await patch(world, address, 3, 'de')
    return reply.status === 409 ? undefined : reply
  })
  assert.deepEqual([fresh.status, fresh.header('upload-offset')], [204, '5'])
  await old.write(LAST_CHUNK)
  const reply = String(await old.rest())
  assert.ok(reply.startsWith('HTTP/1.1 409'), reply)
  assert.ok(!reply.toLowerCase().includes('putio-file-id'), reply)
  await hasContent(world, fresh.header('putio-file-id'), 'abcde')
})

test('tus::an_old_address_never_leads_to_a_new_upload', async (t) => {
  const world = await start(t)
  const other = await start(t)
  const first = await begin(world, 3)
  assert.equal((await patch(world, first, 0, 'a')).status, 204)
  await world.reset()
  for (const one of [world, other]) {
    const fresh = await begin(one, 3)
    const old = first.replace(world.url, one.url)
    assert.equal((await head(one, old)).status, 404)
    for (const place of [0, 1]) assert.equal((await patch(one, old, place, 'b')).status, 404)
    assert.equal(await offsetOf(one, fresh), 0)
  }
})

test('tus::an_upload_that_does_not_fit_blocks_no_other', async (t) => {
  const world = await start(t)
  assert.equal((await create(world, NAME, FILMS_64, 64 * MB + 1)).status, 413)
  const content = Buffer.alloc(40 * MB, 7)
  const uploads = [await begin(world, content.length), await begin(world, content.length)]
  assert.equal((await patch(world, uploads[0], 0, content)).status, 204)
  assert.equal((await patch(world, uploads[1], 0, content)).status, 413)
  assert.equal((await create(world, NAME, FILMS_64, 40 * MB)).status, 413)
  assert.equal((await head(world, uploads[1])).status, 404)
  const small = await begin(world, 20 * MB)
  assert.equal((await patch(world, small, 0, content.subarray(0, 20 * MB))).status, 204)
})

test('tus::a_short_part_does_not_use_up_the_fault', async (t) => {
  const world = await start(t)
  const address = await begin(world, 10)
  const effect = { stop_upload_after: 4 }
  await setFault(world, 'uploads.append', effect)
  const short = await patchWithoutEnd(world, address, 'ab')
  await short.write(LAST_CHUNK)
  assert.ok(String(await short.rest()).startsWith('HTTP/1.1 204'))
  const [state] = await world.faults()
  assert.deepEqual([state.times, state.acted], [1, 0])

  const long = await patchWithoutEnd(world, address, 'cccccccc', { offset: 2, end: LAST_CHUNK })
  assert.equal(String(await long.rest()), '')
  assert.equal(await offsetOf(world, address), 6)
  const named = (await cliLog(world)).filter(({ fault }) => (fault ?? null) !== null)
  assert.equal(named.length, 1)
  assert.deepEqual([named[0].fault, named[0].status ?? null], [effect, null])
})

test('tus::one_request_uses_one_fault', async (t) => {
  const faults = [{ delay_ms: 1 }, { stop_upload_after: 1 }]
    .map((effect) => ({ operation: 'uploads.append', effect, times: 1 }))
  const world = await (await start(t)).world({ situation: { faults } })
  const address = await begin(world, 4)
  assert.equal((await patch(world, address, 0, 'ab')).status, 204)
  const left = await world.faults()
  assert.deepEqual([left[0].acted, left[1].acted], [1, 0])
})

// Transfers

const LINK = 'https://example.com/films/Tide%20Pools.mp4'
const MAGNET = 'magnet:?xt=urn:btih:0000&dn=Night+Train'

const add = async (world, url) =>
  (await posts(world, '/v2/transfers/add', { url, save_parent_id: FILMS })).transfer.id
const transferOf = async (world, id) => (await read(world, `/v2/transfers/${id}`)).body.transfer
const list = async (world) => (await read(world, '/v2/transfers/list')).body
const countOf = async (world) => (await read(world, '/v2/transfers/count')).body.count
const idsOf = ({ transfers }) => transfers.map(({ id }) => id)

async function progress(world, id) {
  const transfer = await transferOf(world, id)
  return [transfer.status, transfer.percent_done, transfer.completion_percent]
}

async function history(world) {
  const { status, body } = await read(world, '/v2/events/list')
  assert.equal(status, 200, JSON.stringify(body))
  assert.ok(Array.isArray(body.events))
  return body.events
}

test('transfers::the_clock_finishes_a_transfer_and_its_file_plays', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const original = await history(world)
  const id = await add(world, LINK)
  for (const [time, expected] of [
    ['10:00:00', ['IN_QUEUE', 0, 0]],
    ['10:00:02', ['DOWNLOADING', 0, 0]],
    ['10:00:07', ['DOWNLOADING', 50, 0]],
    ['10:00:13', ['COMPLETING', 100, 50]],
    ['10:00:20', ['COMPLETED', 100, 100]],
  ]) {
    await at(world, time)
    assert.deepEqual(await progress(world, id), expected, time)
  }
  await at(world, '12:00:00')
  const done = await transferOf(world, id)
  assert.equal(done.finished_at, '2030-01-01T10:00:14')
  assert.equal(done.userfile_exists, true)

  const file = done.file_id
  const details = (await read(world, `/v2/files/${file}`)).body.file
  assert.deepEqual([details.name, details.parent_id, details.size], ['Tide Pools.mp4', FILMS, VIDEO.length])
  const events = await history(world)
  assert.equal(events.length, original.length + 1)
  assert.deepEqual(events.slice(1), original)
  assert.deepEqual(events[0], {
    type: 'transfer_completed',
    id: 4,
    user_id: 1,
    created_at: '2030-01-01T10:00:14',
    file_id: file,
    source: LINK,
    transfer_name: 'Tide Pools.mp4',
    transfer_size: VIDEO.length,
  })
  assert.equal((await read(world, `/v2/files/${file}/hls/media.m3u8`)).status, 200)

  await at(world, '09:00:00')
  assert.deepEqual(await progress(world, id), ['COMPLETED', 100, 100])
  await post(world, '/v2/files/delete', { file_ids: String(file) })
  assert.equal((await transferOf(world, id)).userfile_exists, false)
  assert.deepEqual(await history(world), events)
})

test('transfers::history_records_only_transfers_that_finish_while_it_is_on', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const original = await history(world)
  const first = await add(world, LINK)
  const settings = '/v2/account/settings'
  const save = (enabled) => posts(world, settings, { history_enabled: enabled })

  await at(world, '10:00:13')
  const invalid = { history_enabled: false, played_threshold_percent: 101 }
  isError(await post(world, settings, invalid), 400, 'INVALID_VALUE')
  assert.equal((await read(world, settings)).body.settings.history_enabled, true)
  assert.deepEqual(await history(world), original)
  await save(false)
  assert.deepEqual(await history(world), [])

  await at(world, '10:00:14')
  assert.equal((await transferOf(world, first)).status, 'COMPLETED')
  assert.deepEqual(await history(world), [])
  const second = await add(world, MAGNET)
  await at(world, '10:00:27')
  await save(true)
  assert.deepEqual(await history(world), [])

  await at(world, '10:00:28')
  const events = await history(world)
  assert.equal(events.length, 1)
  assert.equal(events[0].file_id, (await transferOf(world, second)).file_id)
  assert.equal(events[0].source, MAGNET)
  assert.equal(events[0].transfer_name, 'Night Train')
  assert.ok(events[0].id > original[0].id)
  await save(true)
  assert.deepEqual(await history(world), events)

  await world.reset()
  assert.deepEqual(await history(world), original)
})

test('transfers::a_failed_transfer_can_start_again', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const good = await add(world, LINK)
  const bad = await add(world, 'https://fail.example/film.mp4')
  await at(world, '10:01:00')
  const failed = await transferOf(world, bad)
  assert.deepEqual([failed.status, failed.file_id ?? null], ['ERROR', null])
  assert.equal(typeof failed.error_message, 'string')
  const retry = (id) => post(world, '/v2/transfers/retry', { id })
  assert.equal((await retry(good)).status, 403)
  assert.equal((await retry(1)).status, 404)
  const again = await retry(bad)
  assert.deepEqual([again.status, again.body.transfer.status], [200, 'IN_QUEUE'])
  assert.equal(again.body.transfer.error_message ?? null, null)
  await at(world, '10:01:03')
  assert.equal((await progress(world, bad))[0], 'DOWNLOADING')
})

test('transfers::a_failed_transfer_says_the_reason_that_its_link_gives', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const chosen = await add(world, 'https://fail.example/sample.mkv?reason=Source%20offline#part')
  const plain = await add(world, 'https://fail.example/sample.mkv')
  const blank = await add(world, 'https://fail.example/sample.mkv?reason=%20')
  const good = await add(world, 'https://example.com/films/Tide%20Pools.mp4?reason=Source%20offline')
  const message = async (id) => (await transferOf(world, id)).error_message ?? null
  assert.equal(await message(chosen), null)
  await at(world, '10:00:07')
  assert.equal(await message(chosen), 'Source offline')
  const usual = 'putemu fails every download from fail.example'
  assert.equal(await message(plain), usual)
  assert.equal(await message(blank), usual)
  assert.equal((await transferOf(world, chosen)).name, 'sample.mkv')
  await at(world, '10:00:14')
  assert.equal((await transferOf(world, good)).status, 'COMPLETED')
  assert.equal(await message(good), null)

  const again = await post(world, '/v2/transfers/retry', { id: chosen })
  assert.deepEqual([again.status, again.body.transfer.error_message ?? null], [200, null])
  await at(world, '10:00:21')
  assert.equal(await message(chosen), 'Source offline')
})

test('transfers::lists_the_newest_first_in_pages', async (t) => {
  const world = await start(t)
  const added = []
  for (let count = 0; count < 5; count += 1) added.push(await add(world, MAGNET))
  const all = await list(world)
  assert.deepEqual([idsOf(all), all.total ?? null], [added, null])
  assert.deepEqual((await read(world, '/v2/transfers/list?per_page=0')).body, all)
  assert.equal(all.transfers[0].name, 'Night Train')
  assert.equal(all.transfers[0].type, 'TORRENT')

  let page = (await read(world, '/v2/transfers/list?per_page=2')).body
  assert.equal(page.total, 5)
  const found = idsOf(page)
  while (typeof page.cursor === 'string') {
    page = (await post(world, '/v2/transfers/list/continue', { cursor: page.cursor })).body
    assert.ok(idsOf(page).length <= 2, JSON.stringify(page))
    found.push(...idsOf(page))
    assert.ok(found.length <= added.length, 'the pages never end')
  }
  assert.deepEqual(found, added.toReversed())
  assert.equal((await post(world, '/v2/transfers/list/continue', { cursor: 'nope' })).status, 400)
})

test('transfers::cancels_and_cleans', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  await posts(world, '/v2/events/delete', {})
  const first = await add(world, LINK)
  const second = await add(world, LINK)
  const failed = await add(world, 'https://fail.example/')
  await at(world, '11:00:00')
  const active = await add(world, LINK)
  const files = []
  for (const id of [second, first]) files.push((await transferOf(world, id)).file_id)
  const clean = async (body) => (await post(world, '/v2/transfers/clean', body)).body.deleted_ids
  assert.deepEqual(await clean({ transfer_ids: `${first},${active}` }), [first])
  assert.deepEqual(await clean({}), [second])
  assert.equal(await countOf(world), 2)
  await posts(world, '/v2/transfers/cancel', { transfer_ids: String(active) })
  await at(world, '12:00:00')
  assert.deepEqual(idsOf(await list(world)), [failed])
  const found = await names(world, FILMS)
  assert.equal(found.filter((name) => name.startsWith('Tide Pools')).length, 2, String(found))
  const completed = (await history(world))
    .filter(({ type }) => type === 'transfer_completed')
    .map((event) => event.file_id)
  assert.deepEqual(completed, files)
})

test('transfers::clears_transfers_with_the_account', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  await add(world, LINK)
  await at(world, '11:00:00')
  const active = await add(world, LINK)
  await posts(world, '/v2/account/clear', { finished_transfers: true })
  assert.deepEqual(idsOf(await list(world)), [active])
  await posts(world, '/v2/account/clear', { active_transfers: true })
  assert.equal(await countOf(world), 0)
})

test('transfers::says_which_links_are_wrong', async (t) => {
  const world = await start(t)
  const addMany = (urls) => post(world, '/v2/transfers/add-multi', { urls })
  const sent = await addMany(JSON.stringify([
    { url: LINK },
    { url: 'nope' },
    { url: '' },
    { url: MAGNET, save_parent_id: 1001 },
    { url: MAGNET, save_parent_id: 999_999 },
  ]))
  assert.deepEqual([sent.status, idsOf(sent.body).length], [200, 1])
  assert.deepEqual(sent.body.errors.map((error) => error.error_type), [
    'UNSUPPORTED_URI_SCHEME',
    'EMPTY_URL',
    'PARENT_NOT_A_FOLDER',
    'PARENT_NOT_FOUND',
  ])
  assert.equal(await countOf(world), 1)
  for (const [urls, status] of [
    ['nope', 400],
    [JSON.stringify([{ url: LINK }, { url: LINK, save_parent_id: '101' }]), 400],
    [JSON.stringify([{ url: LINK, new: 1 }]), 501],
    [JSON.stringify(Array(101).fill({ url: LINK })), 403],
  ]) {
    assert.equal((await addMany(urls)).status, status, urls.slice(0, 80))
  }
  assert.equal(await countOf(world), 1)
})

test('transfers::only_an_active_torrent_asks_its_trackers_again', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const link = await add(world, LINK)
  const magnet = await add(world, MAGNET)
  const ask = async (id) => {
    const { status, body } = await post(world, '/v2/transfers/reannounce', { id })
    return [status, body.error_type ?? null]
  }
  assert.deepEqual(await ask(link), [400, 'NOT_TORRENT'])
  assert.deepEqual(await ask(magnet), [200, null])
  await at(world, '11:00:00')
  assert.deepEqual(await ask(magnet), [400, 'TORRENT_NOT_ACTIVE'])
})

test('transfers::keeps_a_callback_address_and_never_calls_it', async (t) => {
  const world = await start(t)
  await at(world, '10:00:00')
  const callers = []
  const listener = net.createServer((socket) => {
    callers.push(socket.remotePort)
    socket.on('error', () => {})
    socket.destroy()
  })
  t.after(() => listener.close())
  await new Promise((resolve) => listener.listen(0, '127.0.0.1', resolve))
  const { port } = listener.address()
  const callback = `http://127.0.0.1:${port}/done`
  const one = { url: LINK, callback_url: callback }
  const failing = { url: 'https://fail.example/', callback_url: callback }
  const plain = { url: LINK, callback_url: null }
  await post(world, '/v2/transfers/add', one)
  await posts(world, '/v2/transfers/add-multi', { urls: JSON.stringify([one, failing, plain]) })
  await at(world, '11:00:00')
  const { transfers } = await list(world)
  assert.deepEqual(transfers.slice(0, 4).map((each) => [each.status, each.callback_url ?? null]), [
    ['COMPLETED', callback],
    ['COMPLETED', callback],
    ['ERROR', callback],
    ['COMPLETED', null],
  ])
  const wrong = { urls: JSON.stringify([{ url: LINK, callback_url: 1 }]) }
  await posts(world, '/v2/transfers/add-multi', wrong, 400)
  assert.deepEqual(await cliLog(world, '--unknown'), [])

  assert.deepEqual(await world.emulator.stop(), { code: 0, signal: null })
  // The listener takes connections in order, so every older one is counted before this one.
  const own = net.connect(port, '127.0.0.1')
  own.on('error', () => {})
  await new Promise((resolve) => own.once('connect', resolve))
  const { localPort } = own
  await waitFor('the own connection', () => (callers.includes(localPort) ? true : undefined))
  own.destroy()
  assert.deepEqual(callers, [localPort])
})
