// Playback, conversions and the playback journey under concurrent faults.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { test } from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'

import { DEADLINE, start } from './harness.mjs'

const asset = (name) => readFileSync(new URL(`../../assets/${name}`, import.meta.url))
const VIDEO = asset('counter.mp4')
const VIDEO_PATH = '/v2/files/1001'

/** Asks for a full link of an emulator. It never follows a redirect. */
function ask(url) {
  assert.equal(new URL(url).hostname, '127.0.0.1', 'a link to another host')
  return new Promise((resolve, reject) => {
    const request = http.get(url, { agent: false, signal: AbortSignal.timeout(DEADLINE * 2) }, (response) => {
      const chunks = []
      response.on('error', reject)
      response.on('data', (chunk) => chunks.push(chunk))
      response.on('end', () => resolve({
        status: response.statusCode,
        location: response.headers.location ?? '',
        bytes: Buffer.concat(chunks),
      }))
    })
    request.on('error', reject)
  })
}

/** The answer, where it sends the client, and the text of what is there. */
async function read(url) {
  const { status, location, bytes } = await ask(url)
  return { status, location, text: bytes.toString() }
}

/** What a player gets from a link, after its redirects. */
async function bytes(url) {
  let next = url
  for (let step = 0; step <= 10; step += 1) {
    const reply = await ask(next)
    assert.ok(reply.status < 400, `${reply.status} from ${next}`)
    if (reply.status < 300) return reply.bytes
    assert.ok(reply.location, `no location from ${next}`)
    next = new URL(reply.location, next).href
  }
  return assert.fail(`too many redirects from ${url}`)
}

const length = async (url) => (await bytes(url)).length
const answer = async (url) => (await ask(url)).status

/** Asks with the token in the link. */
function query(world, path) {
  return world.get(`${path}${path.includes('?') ? '&' : '?'}oauth_token=${world.token}`, null)
}

const at = (world, time) => world.at(`2030-01-01T${time}Z`)

/** The status and the error type of a write. */
async function outcome(sent) {
  const { status, json } = await sent
  return [status, json?.error_type ?? null]
}

function first(list) {
  assert.ok(list.length > 0, 'an empty list')
  return list[0]
}

const lines = (text) => text.split(/\r?\n/)

// Playback

function locations(playlist) {
  return playlist.split('<location>').slice(1).map((part) => {
    const end = part.indexOf('</location>')
    assert.notEqual(end, -1, part)
    return part.slice(0, end).replaceAll('&amp;', '&')
  })
}

async function position(world) {
  return (await query(world, `${VIDEO_PATH}/start-from`)).json.start_from
}

/** The links in an HLS playlist. */
const urls = (playlist) => playlist.split(/["\n]/).filter((part) => part.startsWith('http'))

const signed = (world, name, token) => `${world.url}${VIDEO_PATH}/${name}?oauth_token=${token}`

const master = async (world) => (await read(signed(world, 'hls/media.m3u8', world.token))).text

/** The links to a video with this download token, and those that they lead to. */
async function links(world, token) {
  const found = ['hls/media.m3u8', 'stream', 'subtitles/download-1002', 'xspf']
    .map((name) => signed(world, name, token))
  const [hls, stream, , xspf] = found
  const playlists = urls((await read(hls)).text)
  for (const playlist of playlists) found.push(first(urls((await read(playlist)).text)))
  found.push((await read(stream)).location)
  found.push(first(locations((await read(xspf)).text)))
  return [...found, ...playlists]
}

async function allAnswer(list) {
  for (const url of list) {
    const status = await answer(url)
    assert.ok(status < 400, `${status} from ${url}`)
  }
}

/** Opens the video and reads the head of the reply. `take` then gives exactly this many bytes. */
async function openVideo(t, world) {
  const socket = net.connect({ host: '127.0.0.1', port: world.port, noDelay: true })
  t.after(() => socket.destroy())
  socket.setTimeout(DEADLINE, () => socket.destroy(new Error('the video is silent')))
  const chunks = socket[Symbol.asyncIterator]()
  let ready = Buffer.alloc(0)
  const more = async () => {
    const { done, value } = await chunks.next()
    assert.ok(!done, 'the video ended too early')
    ready = Buffer.concat([ready, value])
  }
  const take = async (size) => {
    while (ready.length < size) await more()
    const taken = ready.subarray(0, size)
    ready = ready.subarray(size)
    return taken
  }
  socket.write(`GET ${world.path(world.video)} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
  while (!ready.includes('\r\n\r\n')) await more()
  const head = (await take(ready.indexOf('\r\n\r\n') + 4)).toString().toLowerCase()
  assert.ok(head.includes(`content-length: ${VIDEO.length}\r\n`), head)
  return take
}

test('playback::every_link_to_a_video_gives_the_video', async (t) => {
  const world = await start(t)
  const link = (name) => signed(world, name, 'putemu-token')
  const download = await read(link('download'))
  assert.equal(download.status, 302)
  assert.equal(await length(download.location), VIDEO.length)

  const { url } = (await query(world, `${VIDEO_PATH}/url`)).json
  assert.equal(await length(url), VIDEO.length)

  const playlist = await read(link('xspf'))
  assert.equal(playlist.status, 200)
  assert.equal(locations(playlist.text).length, 1)
  assert.equal(await length(locations(playlist.text)[0]), VIDEO.length)
})

test('playback::the_playlist_of_a_folder_has_its_own_videos', async (t) => {
  const world = await start(t)
  const path = (id) => `/v2/files/${id}/xspf?oauth_token=putemu-token`
  const videos = locations((await read(`${world.url}${path(103)}`)).text)
  assert.equal(videos.length, 2)
  for (const video of videos) assert.equal(await length(video), VIDEO.length)
  assert.equal((await world.get(path(102), null)).status, 404)
})

test('playback::a_form_saves_and_clears_the_position', async (t) => {
  const world = await start(t)
  const path = `${VIDEO_PATH}/start-from`
  const save = async (time) => (await world.post(path, { time })).status
  assert.deepEqual([await save(42), await position(world)], [200, 42])
  assert.deepEqual([await save(-1), await position(world)], [400, 42])
  assert.equal((await world.post(`${path}/delete`, {})).status, 200)
  assert.equal(await position(world), 0)
})

test('playback::a_list_keeps_its_content_type_on_the_next_page', async (t) => {
  const world = await start(t)
  const folder = { name: 'Extras', parent_id: 103 }
  assert.equal((await world.post('/v2/files/create-folder', folder)).status, 200)
  const list = '/v2/files/list?parent_id=103&per_page=1&content_type=video/mp4'
  const one = (await query(world, list)).json
  const two = (await world.post('/v2/files/list/continue', { cursor: one.cursor })).json
  assert.deepEqual([one.files[0].id, two.files[0].id], [1003, 1004])
  assert.equal(two.cursor ?? null, null)
  const plain = (await query(world, `${list}&no_cursor=1`)).json
  assert.equal(plain.cursor ?? null, null)
})

test('playback::a_watched_video_keeps_its_position', async (t) => {
  const world = await start(t)
  const send = (path, body) => outcome(world.post(path, body))
  const startFrom = `${VIDEO_PATH}/start-from`
  const save = () => send(startFrom, { time: 42 })
  const mark = (watched) => send('/v2/files/watch-status', { file_ids: '1001', watched })
  const set = async (name, value) => (await send('/v2/account/settings', { [name]: value }))[0]
  const fine = [200, null]
  assert.deepEqual([await mark(true), await position(world)], [fine, 1])
  assert.deepEqual([await save(), await mark(true), await position(world)], [fine, fine, 42])
  assert.deepEqual([await mark(false), await position(world)], [fine, 0])

  await save()
  assert.equal(await set('use_start_from', false), 200)
  for (const refused of [await save(), await mark(true), await mark(false)]) {
    assert.deepEqual(refused, [400, 'FEATURE_DISABLED'])
  }
  assert.equal(await position(world), 42)
  assert.deepEqual(await send(`${startFrom}/delete`, {}), fine)
  assert.equal(await position(world), 0)

  assert.equal(await set('use_start_from', true), 200)
  const ids = { file_ids: '1001' }
  for (const clearsFromTrash of [false, true]) {
    await save()
    if (clearsFromTrash) assert.deepEqual(await send('/v2/files/delete', ids), fine)
    assert.equal(await set('start_from', false), 200)
    if (clearsFromTrash) assert.deepEqual(await send('/v2/trash/restore', ids), fine)
    assert.equal(await position(world), 0)
  }
})

test('playback::the_default_master_has_no_second_audio_track', async (t) => {
  const world = await start(t)
  const text = await master(world)
  assert.ok(!text.includes('TYPE=AUDIO'), text)
  assert.ok(!text.includes('AUDIO="aud0"'), text)
  assert.equal(urls(text).length, 3, text)
  const audio = `${world.url}/hls/playlist/audio-1001/index-a1.m3u8?oauth_token=${world.token}`
  assert.equal(await answer(audio), 404)
})

test('playback::a_world_can_offer_two_audio_tracks_that_sound_different', async (t) => {
  const multi = await (await start(t)).world({ situation: { multi_audio: true } })
  const text = await master(multi)
  const tracks = lines(text).filter((line) => line.startsWith('#EXT-X-MEDIA:TYPE=AUDIO'))
  assert.equal(tracks.length, 2, text)
  assert.ok(text.includes('AUDIO="aud0"'))
  assert.ok(text.includes('TYPE=SUBTITLES'))
  const expected = [
    ['LANGUAGE="en"', 'NAME="English"', 'DEFAULT=YES', 'index-a1.m3u8'],
    ['LANGUAGE="tr"', 'NAME="Turkish"', 'DEFAULT=NO'],
  ]
  for (const [index, parts] of expected.entries()) {
    for (const part of [...parts, 'GROUP-ID="aud0"', 'AUTOSELECT=YES']) {
      assert.ok(tracks[index].includes(part), `${part} is not in ${tracks[index]}`)
    }
  }

  const playlist = async (url) => {
    const found = (await read(url)).text
    assert.ok(lines(found).includes('#EXT-X-TARGETDURATION:10'), found)
    return found
  }
  const variant = urls(text).find((url) => url.includes('/index-v1-a1.m3u8'))
  assert.ok(variant, text)
  const video = urls(await playlist(variant))
  const playedVideo = []
  for (const segment of video) {
    assert.equal(await answer(segment), 200, segment)
    playedVideo.push(await bytes(segment))
  }
  assert.ok(Buffer.concat(playedVideo).equals(asset('counter-video.ts')))

  const audio = async (track, fixture) => {
    const found = urls(track)
    assert.equal(found.length, 1, track)
    const list = await playlist(found[0])
    const segments = urls(list)
    assert.equal(segments.length, video.length)
    const played = []
    for (const url of segments) {
      assert.ok(url.includes('/hls/stream-audio/'), url)
      const part = await bytes(url)
      assert.equal(part[0], 0x47, url)
      played.push(part)
    }
    assert.ok(Buffer.concat(played).equals(fixture), track)
    const durations = lines(list).filter((line) => line.startsWith('#EXTINF:'))
    assert.equal(durations.length, video.length)
    return durations
  }
  const english = await audio(tracks[0], asset('counter-a1.ts'))
  const turkish = await audio(tracks[1], asset('counter-a2.ts'))
  assert.deepEqual(english, turkish)
})

test('playback::an_expired_link_answers_401_until_the_client_asks_for_a_new_token', async (t) => {
  const world = await start(t)
  const other = await world.world()
  const token = async () => {
    const { info } = (await query(world, '/v2/account/info?download_token=1')).json
    assert.equal(typeof info.download_token, 'string')
    return info.download_token
  }
  const original = await token()
  const known = [original]
  for (let round = 0; round < 2; round += 1) {
    const old = await links(world, known.at(-1))
    await allAnswer(old)
    await world.control('POST', 'links/expire')
    for (const url of old) assert.equal(await answer(url), 401, url)
    const renewed = await token()
    assert.ok(!known.includes(renewed), renewed)
    await allAnswer(await links(world, renewed))
    known.push(renewed)
  }
  assert.equal(await answer(world.video), 401)
  assert.equal(await answer(other.video), 200)
  await world.reset()
  assert.equal(await token(), original)
  assert.equal(await answer(world.video), 200)
})

test('playback::a_video_that_plays_goes_on_when_its_link_expires', async (t) => {
  const world = await start(t)
  await world.fault('media.content', { bytes_per_second: 1_000_000 })
  const take = await openVideo(t, world)
  const beginning = await take(1000)
  await world.control('POST', 'links/expire')
  assert.equal(await answer(world.video), 401)
  const others = await take(VIDEO.length - 1000)
  assert.ok(Buffer.concat([beginning, others]).equals(VIDEO))
})

test('playback::hidden_subtitles_come_only_when_a_client_asks', async (t) => {
  const world = await start(t)
  const counts = async () => {
    const found = []
    for (const option of ['', '&subtitle_key=all', '&max_subtitle_count=-1', '&max_subtitle_count=0']) {
      const { text } = await read(`${signed(world, 'hls/media.m3u8', 'putemu-token')}${option}`)
      found.push(text.split('TYPE=SUBTITLES').length - 1)
    }
    return found
  }
  assert.deepEqual(await counts(), [1, 1, 1, 0])
  assert.equal((await world.post('/v2/account/settings', { hide_subtitles: true })).status, 200)
  assert.deepEqual(await counts(), [0, 0, 1, 0])
})

// Conversions

/** Downloads a video that put.io converts before it plays. */
async function addVideo(world, name) {
  await at(world, '09:00:00')
  const added = await world.post('/v2/transfers/add', {
    url: `https://example.com/${name}`, save_parent_id: 102,
  })
  await at(world, '10:00:00')
  const { transfer } = (await query(world, `/v2/transfers/${added.json.transfer.id}`)).json
  assert.ok(Number.isSafeInteger(transfer.file_id) && transfer.file_id >= 0)
  return transfer.file_id
}

const file = async (world, id) =>
  (await query(world, `/v2/files/${id}?mp4_status=1&mp4_stream_url=1`)).json.file

const queue = async (world) => (await query(world, '/v2/mp4/queue')).json.mp4s

/** The conversion of one video: how a client starts it and asks about it. */
function conversion(world, id) {
  const path = `/v2/files/${id}/mp4`
  return { path, begin: () => world.post(path, {}), state: async () => (await query(world, path)).json }
}

test('conversions::rejects_mp4_status_for_a_folder', async (t) => {
  const world = await start(t)
  assert.deepEqual(await outcome(query(world, '/v2/files/101/mp4')), [400, 'NotFile'])
})

test('conversions::a_video_gets_a_copy_that_plays', async (t) => {
  const world = await start(t)
  const id = await addVideo(world, 'Tide.mkv')
  const before = await file(world, id)
  assert.deepEqual(
    [before.need_convert, before.is_mp4_available, before.mp4_size ?? null],
    [true, false, null],
  )
  assert.ok(!Object.hasOwn(before, 'mp4_stream_url'))
  const { begin, state } = conversion(world, id)
  const save = `/v2/files/${id}/put-mp4-to-my-folders`
  assert.equal((await query(world, save)).json.error_type, 'MP4_NOT_FOUND')

  assert.deepEqual((await begin()).json.mp4, { id, status: 'IN_QUEUE' })
  await at(world, '10:00:07')
  const half = { id, percent_done: 50, status: 'CONVERTING' }
  assert.deepEqual((await state()).mp4, half)
  assert.deepEqual((await begin()).json.mp4, half)
  assert.deepEqual(await queue(world), [{ ...half, name: 'Tide.mkv' }])

  await at(world, '10:00:12')
  const done = { id, percent_done: 100, size: VIDEO.length, status: 'COMPLETED' }
  assert.deepEqual((await state()).mp4, done)
  assert.deepEqual(await queue(world), [])
  const after = await file(world, id)
  assert.deepEqual([after.is_mp4_available, after.mp4_size], [true, VIDEO.length])
  assert.ok((await bytes(after.mp4_stream_url)).equals(VIDEO))

  assert.equal((await query(world, save)).status, 200)
  const { files } = (await query(world, '/v2/files/list?parent_id=102')).json
  assert.deepEqual(files.map(({ name }) => name), ['Low Tide', 'Tide.mkv', 'Tide.mp4'])
})

test('conversions::a_conversion_can_fail_and_start_again', async (t) => {
  const world = await start(t)
  const id = await addVideo(world, 'fail.mkv')
  const { begin, state } = conversion(world, id)
  await begin()
  await at(world, '10:01:00')
  assert.deepEqual((await state()).mp4, { id, status: 'ERROR' })
  assert.equal((await file(world, id)).is_mp4_available, false)
  assert.deepEqual(await queue(world), [])
  assert.deepEqual((await begin()).json.mp4, { id, status: 'IN_QUEUE' })
})

test('conversions::a_conversion_can_fail_in_the_start_reply', async (t) => {
  const world = await start(t)
  const id = await addVideo(world, 'Fail-start.mkv')
  const { begin, state } = conversion(world, id)
  const failed = { id, status: 'ERROR' }
  const reply = { status: 'OK', mp4: failed }
  const started = await begin()
  assert.deepEqual([started.status, started.json], [200, reply])
  assert.deepEqual(await queue(world), [])
  await at(world, '10:01:00')
  assert.deepEqual(await state(), reply)
  assert.equal((await file(world, id)).is_mp4_available, false)
  assert.deepEqual((await begin()).json, reply)

  const rename = { file_id: id, name: 'Tide.mkv' }
  assert.equal((await world.post('/v2/files/rename', rename)).status, 200)
  assert.deepEqual((await state()).mp4, failed)
  assert.equal((await begin()).json.mp4.status, 'IN_QUEUE')
  assert.equal((await queue(world))[0].id, id)
  await at(world, '10:01:12')
  assert.equal((await state()).mp4.status, 'COMPLETED')
})

test('conversions::converts_the_videos_of_chosen_folders', async (t) => {
  const world = await start(t)
  const id = await addVideo(world, 'Tide.mkv')
  const convert = async (ids) =>
    (await world.post('/v2/files/convert_mp4', { file_ids: ids })).json.count
  assert.equal(await convert('101,1001'), 0)
  assert.equal(await convert('102'), 1)
  assert.equal(await convert(`102,${id}`), 0)
  assert.equal((await queue(world))[0].id, id)
  const none = { id: 1001, status: 'NOT_AVAILABLE' }
  assert.deepEqual((await conversion(world, 1001).begin()).json.mp4, none)
  assert.deepEqual(await outcome(conversion(world, 1002).begin()), [400, 'INVALID_MEDIA'])
})

test('conversions::a_client_cancels_a_conversion', async (t) => {
  const world = await start(t)
  const id = await addVideo(world, 'Tide.mkv')
  const { path, begin, state } = conversion(world, id)
  const headers = { authorization: 'Bearer putemu-token' }
  const cancel = () => outcome(world.send('DELETE', path, { headers }))
  assert.deepEqual(await cancel(), [400, 'MP4_NOT_FOUND'])
  // One is on its way, and one is done.
  for (const time of ['10:00:07', '11:00:00']) {
    await at(world, '10:00:00')
    await begin()
    await at(world, time)
    assert.deepEqual(await cancel(), [200, null])
    await at(world, '12:00:00')
    assert.deepEqual((await state()).mp4, { id, status: 'NOT_AVAILABLE' })
    assert.deepEqual(await queue(world), [])
    assert.equal((await file(world, id)).is_mp4_available, false)
  }
})

// Journey

/** Runs a command of the binary next to this world and gives its output. It has to work. */
async function run(world, args) {
  const { folder } = world.emulator
  const child = spawn(process.env.PUTILATOR || process.env.PUTEMU, args, {
    cwd: folder,
    env: { HOME: folder, XDG_CACHE_HOME: `${folder}/cache`, TMPDIR: folder },
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: DEADLINE * 2,
    killSignal: 'SIGKILL',
  })
  const output = { stdout: '', stderr: '' }
  for (const name of ['stdout', 'stderr']) {
    child[name].setEncoding('utf8')
    child[name].on('data', (text) => { output[name] += text })
  }
  const code = await new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('close', resolve)
  })
  assert.equal(code, 0, `${args.join(' ')}: ${output.stderr}`)
  return output.stdout
}

const command = (world, ...args) => run(world, ['--json', '--port', String(world.port), ...args])

const records = (output) => output.split('\n').filter(Boolean).map((line) => JSON.parse(line))

/** What a person does on a TV: sign in, browse, watch a part and come back. */
async function journey(world) {
  const status = async (method, path, body) => (await world.send(method, path, { body })).status
  await world.at('2030-02-03T04:05:06Z')
  const { code } = (await world.get('/v2/oauth2/oob/code?app_id=1', null)).json
  assert.equal(typeof code, 'string')
  await command(world, 'approve', code)
  const checked = (await world.get(`/v2/oauth2/oob/code/${code}`, null)).json
  assert.equal(typeof checked.oauth_token, 'string')
  const token = `oauth_token=${checked.oauth_token}`

  for (const folder of [0, 101]) {
    assert.equal(await status('GET', `/v2/files/list?parent_id=${folder}&${token}`), 200)
  }
  await world.fault('files.hls', { status: 503 }, { times: 1 })
  const video = `${VIDEO_PATH}/hls/media.m3u8?${token}`
  assert.deepEqual([await status('GET', video), await status('GET', video)], [503, 200])
  assert.equal(await status('GET', `/stream/1001?${token}`), 200)
  assert.equal(await status('POST', `${VIDEO_PATH}/start-from/set?${token}`, '{"time":30}'), 200)
  assert.equal(await status('PUT', `/v2/config/theme?${token}`, '{"value":"dark"}'), 200)
  assert.equal(await status('GET', '/v2/nothing'), 501)
}

/** Everything that a client or a test can see, without what differs by design. */
async function view(world) {
  const parts = [await world.control('GET', 'log'), await world.control('GET', 'fault')]
  const paths = ['/v2/account/info?download_token=1', '/v2/config', '/v2/trash/list']
  for (const folder of [0, 101, 102, 103]) paths.push(`/v2/files/list?parent_id=${folder}`)
  for (const path of paths) parts.push((await world.get(path)).json ?? null)
  assert.ok(world.token.endsWith('-token'))
  const name = world.token.slice(0, -'-token'.length)
  return JSON.stringify(parts).replaceAll(world.url, 'URL').replaceAll(name, 'NAME')
}

/** Makes the same second world every time, so only its neighbor differs. */
async function secondWorld(first) {
  const world = await first.world()
  await journey(world)
  return view(world)
}

/** Opens many connections for one path and reads none of them. */
async function crowd(world, path, done) {
  const open = []
  try {
    // This many connections at once can fail on a busy machine.
    while (!done() && open.length < 50) {
      const socket = net.connect({ host: '127.0.0.1', port: world.port })
      const connected = await new Promise((resolve) => {
        socket.on('error', () => resolve(false))
        socket.once('connect', () => resolve(true))
      })
      if (connected) {
        socket.write(`GET ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
        open.push(socket)
      }
      await sleep(5)
    }
  } finally {
    for (const socket of open) socket.destroy()
  }
}

test('journey::a_journey_is_the_same_next_to_a_world_full_of_faults', async (t) => {
  const alone = await secondWorld(await start(t))
  assert.ok(alone.includes('2030-02-03T04:05:06') && alone.includes('dark'))

  const broken = await start(t)
  const effects = [
    { status: 503 }, { delay_ms: 5 }, { cut_after: 10 }, { stall_after: 10 }, 'lose_reply', 'hold',
  ]
  const operations = records(await run(broken, ['--json', 'operations']))
  const paths = []
  for (const [index, operation] of operations.entries()) {
    await broken.fault(operation.name, effects[index % effects.length])
    if (operation.method === 'GET') {
      const path = operation.path.replaceAll('{id}', '1001').replace(/[{}]/g, '')
      paths.push(`${path}?oauth_token=${broken.token}`)
    }
  }
  assert.ok(paths.length > 0, 'no operation to break')

  let done = false
  const crowds = paths.map((path) => crowd(broken, path, () => done))
  let nextToFaults
  try {
    nextToFaults = await secondWorld(broken)
  } finally {
    done = true
    await Promise.allSettled(crowds)
  }
  assert.equal(nextToFaults, alone)
  assert.ok(records(await command(broken, 'log')).length > 0)
})
