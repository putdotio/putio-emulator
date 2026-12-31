// Files, ownership and sharing links.
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { readFileSync } from 'node:fs'
import net from 'node:net'
import { join } from 'node:path'
import { test } from 'node:test'
import { promisify } from 'node:util'

import { bearer, CREATE_LINK, DEADLINE, start, VIDEO, waitFor } from './harness.mjs'

const FILMS = 101
const SHOWS = 102
const LOW_TIDE = 103
const COUNTER = readFileSync(new URL('../../assets/counter.mp4', import.meta.url))

/** Keeps `30.0` different from `30`, because a client in a typed language sees the difference. */
const exact = (key, value, { source }) =>
  typeof value === 'number' && Number.isInteger(value) && !/^-?\d+$/.test(source)
    ? { notAnInteger: source }
    : value

/** Status and JSON of a reply. The JSON is null when the body is something else. */
async function answer(reply) {
  const { status, bytes } = await reply
  let body = null
  try {
    body = JSON.parse(bytes.toString(), exact)
  } catch {
    // Not every reply is JSON.
  }
  return { status, body }
}

/** Asks with nothing but what the path says. */
const get = (world, path) => answer(world.get(path, null))
const signed = (world, path) => `${path}${path.includes('?') ? '&' : '?'}oauth_token=${world.token}`
/** Asks as the owner, with the token in the query. */
const read = (world, path) => get(world, signed(world, path))
const post = (world, path, body) => answer(world.post(path, body))

function names(list) {
  return list.files.map((file) => {
    assert.equal(typeof file.name, 'string')
    return file.name
  })
}
const namesAt = async (world, path) => names((await read(world, path)).body)
const namesIn = (world, folder) => namesAt(world, `/v2/files/list?parent_id=${folder}`)

async function accepted(world, path, body) {
  const reply = await post(world, path, body)
  assert.equal(reply.status, 200, JSON.stringify(reply.body))
  return reply.body
}

function idOf(created) {
  assert.ok(Number.isSafeInteger(created.file.id) && created.file.id >= 0)
  return created.file.id
}

const create = (world, file) =>
  answer(world.send('POST', signed(world, `/v2/public_share/${file}`)))
const share = async (world, file) => (await create(world, file)).body.public_share
const revoke = async (world, link) =>
  (await world.send('DELETE', signed(world, `/v2/public_share/${link.id}`))).status

async function links(world) {
  const { status, body } = await read(world, '/v2/public_share/list')
  assert.equal(status, 200)
  assert.ok(Array.isArray(body.public_shares))
  return body.public_shares
}

function linkToken(link) {
  assert.equal(typeof link.token, 'string')
  return link.token
}

/** Opens a link in a reply, with only what the link itself carries. */
const open = (world, link) => {
  assert.equal(typeof link, 'string')
  return world.get(world.path(link), null)
}

async function bytesOf(world, link) {
  const reply = await open(world, link)
  assert.equal(reply.status, 200)
  return reply.bytes
}

// files

test('files::a_folder_never_moves_into_itself', async (t) => {
  const world = await start(t)
  for (const target of [SHOWS, LOW_TIDE]) {
    const body = await accepted(world, '/v2/files/move', { file_ids: String(SHOWS), parent_id: target })
    assert.equal(body.errors[0].id, SHOWS, `${target}: ${JSON.stringify(body)}`)
    const list = `/v2/files/list?breadcrumbs=1&parent_id=${LOW_TIDE}`
    assert.equal((await namesAt(world, list)).length, 2)
    assert.equal((await namesIn(world, 0)).length, 2)
  }
})

test('files::a_cursor_selects_all_files_except_some', async (t) => {
  const world = await start(t)
  await accepted(world, '/v2/files/create-folder', { name: 'Zulu', parent_id: FILMS })
  const page = (await read(world, `/v2/files/list?parent_id=${FILMS}&per_page=1`)).body
  assert.deepEqual(names(page), ['Northbound (2019).en.srt'])
  const moved = await post(world, '/v2/files/move', {
    cursor: page.cursor, exclude_ids: String(VIDEO), parent_id: SHOWS,
  })
  assert.deepEqual(moved.body.errors, [])
  assert.deepEqual(await namesIn(world, FILMS), ['Northbound (2019).mp4'])
  assert.deepEqual(await namesIn(world, SHOWS), ['Low Tide', 'Northbound (2019).en.srt', 'Zulu'])
  assert.deepEqual(await namesIn(world, LOW_TIDE), ['Low Tide – Episode 1.mp4', 'Low Tide – Episode 2.mp4'])
})

test('files::a_file_goes_to_the_trash_and_comes_back', async (t) => {
  const world = await start(t)
  const films = { file_ids: String(FILMS) }
  const trash = '/v2/trash/list?per_page=50'

  await accepted(world, '/v2/files/delete', films)
  assert.deepEqual(await namesAt(world, trash), ['Films'])
  assert.deepEqual(await namesIn(world, 0), ['Shows'])
  await accepted(world, '/v2/trash/restore', films)
  assert.deepEqual(await namesIn(world, 0), ['Films', 'Shows'])
  assert.equal((await namesIn(world, FILMS)).length, 2)

  await accepted(world, '/v2/files/delete', films)
  await accepted(world, '/v2/trash/empty', {})
  assert.deepEqual(await namesAt(world, trash), [])

  await accepted(world, '/v2/account/settings', { trash_enabled: false })
  await accepted(world, '/v2/files/delete', { file_ids: String(SHOWS) })
  assert.deepEqual(await namesAt(world, trash), [])
  assert.deepEqual(await namesIn(world, 0), [])
})

test('files::the_trash_keeps_what_a_client_excludes', async (t) => {
  const world = await start(t)
  const extra = idOf(await accepted(world, '/v2/files/create-folder', { name: 'Zulu', parent_id: 0 }))
  for (const id of [FILMS, SHOWS, extra]) {
    await accepted(world, '/v2/files/delete', { file_ids: String(id) })
  }
  const page = (await read(world, '/v2/trash/list?per_page=1')).body
  assert.deepEqual(names(page), ['Zulu'])
  await accepted(world, '/v2/trash/delete', { cursor: page.cursor, exclude_ids: String(SHOWS) })
  assert.deepEqual(await namesAt(world, '/v2/trash/list?per_page=50'), ['Shows'])
  assert.deepEqual(await namesIn(world, 0), [])
})

test('files::a_folder_comes_back_into_a_parent_that_comes_back_later', async (t) => {
  const world = await start(t)
  for (const id of [LOW_TIDE, SHOWS]) await post(world, '/v2/files/delete', { file_ids: String(id) })
  await accepted(world, '/v2/trash/restore', { file_ids: `${LOW_TIDE},${SHOWS}` })
  assert.deepEqual(await namesIn(world, SHOWS), ['Low Tide'])
})

test('files::a_form_saves_subtitle_languages_as_a_list', async (t) => {
  const world = await start(t)
  const path = '/v2/account/settings'
  const sent = await world.send('POST', path, {
    headers: { ...bearer('putemu-token'), 'content-type': 'application/x-www-form-urlencoded' },
    body: 'subtitle_languages=eng,tur',
  })
  assert.equal(sent.status, 200)
  assert.deepEqual((await read(world, path)).body.settings.subtitle_languages, ['eng', 'tur'])
})

test('files::a_restored_folder_never_shares_its_name', async (t) => {
  const world = await start(t)
  const films = { file_ids: String(FILMS) }
  const createFolder = async (name) =>
    idOf(await accepted(world, '/v2/files/create-folder', { name, parent_id: 0 }))
  const restoreNextToAnother = async () => {
    await post(world, '/v2/files/delete', films)
    const other = await createFolder('Films')
    await post(world, '/v2/trash/restore', films)
    const { name } = (await read(world, `/v2/files/${FILMS}`)).body.file
    assert.equal(typeof name, 'string')
    return [other, name]
  }
  const [other, first] = await restoreNextToAnother()
  assert.ok(first.startsWith('Films '), first)

  await post(world, '/v2/files/delete', { file_ids: String(other) })
  await accepted(world, '/v2/files/rename', { file_id: FILMS, name: 'Films' })
  await createFolder(first)
  const [, second] = await restoreNextToAnother()
  assert.ok(second.startsWith('Films '), second)
  assert.notEqual(first, second)
})

// own_files

const situation = () => ({
  situation: {
    files: [
      {
        id: 10, name: 'Films', sort_by: 'DATE_DESC', files: [
          { id: 11, name: 'Dunes.mp4', start_from: 30, created_at: '2026-01-02T12:00:00' },
          {
            id: 12, name: 'Dunes.en.srt',
            text: '1\n00:00:00,000 --> 00:00:09,000\nSand\n',
            language: { code: 'en', name: 'English' },
          },
          { id: 14, name: 'Dunes.zu.srt', language: { code: 'zu', name: 'Zulu', default: true } },
          {
            id: 13, name: 'Dunes.tr.srt',
            text: '1\n00:00:00,000 --> 00:00:09,000\nKum\n',
            language: { code: 'tr', name: 'Turkish', default: true },
          },
        ],
      },
      {
        id: 9000, name: 'Tide.mp4', shared_by: 'kim',
        created_at: '2026-01-02T12:00:00', updated_at: '2026-01-03T12:00:00',
      },
    ],
  },
})

async function text(world, path) {
  const reply = await world.get(signed(world, path), null)
  assert.equal(reply.status, 200)
  return reply.bytes.toString()
}

/** What the `log` command prints about this emulator. */
async function logCommand(world, args) {
  const { folder } = world.emulator
  const { stdout } = await promisify(execFile)(
    process.env.PUTILATOR || process.env.PUTEMU,
    ['--json', '--port', String(world.port), 'log', ...args],
    {
      cwd: folder,
      env: { HOME: folder, XDG_CACHE_HOME: join(folder, 'cache'), TMPDIR: folder },
      timeout: DEADLINE,
    },
  )
  return stdout.split('\n').filter(Boolean).map((line) => JSON.parse(line, exact))
}

test('own_files::only_explicit_pages_have_cursors', async (t) => {
  const files = Array.from({ length: 778 }, (_, index) => ({ id: index + 1, name: `Tide ${index + 1}.mp4` }))
  const world = await (await start(t)).world({ situation: { files } })
  for (const path of ['/v2/files/list?parent_id=0', '/v2/files/search?query=tide']) {
    const { body } = await read(world, path)
    assert.equal(body.total, 778)
    assert.equal(body.cursor, null, 'the field is there, and it is null')
    const first = (await read(world, `${path}&per_page=1`)).body
    assert.equal(typeof first.cursor, 'string')
  }
})

test('own_files::own_files_replace_the_sample_and_come_back_after_a_reset', async (t) => {
  const world = await (await start(t)).world(situation())
  for (let round = 0; round < 2; round += 1) {
    assert.deepEqual(await namesIn(world, 0), ['Films', 'Tide.mp4'])
    assert.deepEqual(await namesIn(world, 10), ['Dunes.en.srt', 'Dunes.tr.srt', 'Dunes.zu.srt', 'Dunes.mp4'])
    assert.equal((await read(world, '/v2/files/1001')).status, 404)
    const dunes = (await read(world, '/v2/files/11')).body.file
    assert.equal(dunes.start_from, 30)
    assert.equal(dunes.is_shared, false)
    assert.equal(dunes.updated_at, '2026-01-02T12:00:00')
    const tide = (await read(world, '/v2/files/9000')).body.file
    assert.equal(tide.is_shared, true)
    assert.equal(tide.updated_at, '2026-01-03T12:00:00')
    const made = await post(world, '/v2/files/create-folder', { name: 'New', parent_id: 0 })
    assert.equal(made.body.file.id, 9001)
    await world.reset()
  }
  assert.ok(world.video.startsWith(world.url))
  assert.equal((await open(world, world.video)).status, 200)
})

test('own_files::shared_with_distinguishes_a_new_folder_from_a_missing_one', async (t) => {
  const world = await start(t)
  const id = idOf((await post(world, '/v2/files/create-folder', { name: 'Archive', parent_id: 0 })).body)
  const path = `/v2/files/${id}/shared-with-v2`
  const empty = { status: 200, body: { status: 'OK', share_type: 'friends', shares: [] } }
  assert.deepEqual(await read(world, path), empty)
  assert.equal((await get(world, path)).status, 401)
  await read(world, `${path}?invented=1`)
  const unknown = await logCommand(world, ['--unknown'])
  assert.equal(unknown.length, 1)
  assert.deepEqual(unknown[0].unknown_options, ['invented'])

  await world.fault('sharing.shared-with-v2', { status: 503 }, { file: id, times: 1 })
  assert.equal((await read(world, path)).status, 503)
  assert.deepEqual(await read(world, path), empty)

  await accepted(world, '/v2/files/delete?skip_trash=true', { file_ids: String(id) })
  const { status, body: error } = await read(world, path)
  assert.equal(status, 404)
  assert.equal(error.status, 'ERROR')
  assert.equal(error.error_type, 'NotFound')
  assert.deepEqual(error.extra, {})
  assert.ok(!Object.hasOwn(error, 'shares'))
})

test('own_files::shared_with_only_answers_for_owned_folders_below_the_root', async (t) => {
  const world = await (await start(t)).world({
    situation: {
      files: [
        { id: 1, name: 'Notes.txt' },
        { id: 2, name: 'Albums', shared_by: 'kim', files: [{ id: 3, name: 'Summer', files: [] }] },
      ],
    },
  })
  for (const id of [0, 1, 2, 3]) {
    const { status, body } = await read(world, `/v2/files/${id}/shared-with-v2`)
    assert.equal(status, 501, String(id))
    assert.equal(body.error_type, 'PUTEMU_UNKNOWN_REQUEST')
  }
})

test('own_files::a_shared_file_is_in_the_shared_list', async (t) => {
  const sample = await start(t)
  const world = await sample.world(situation())
  for (const path of ['/v2/files/list?parent_id=-2', '/v2/files/list/items-shared-with-you']) {
    const { body } = await read(world, path)
    assert.deepEqual(names(body), ['Tide.mp4'])
    assert.equal(body.total, 1)
    assert.deepEqual(await namesAt(sample, path), [])
  }
})

test('own_files::the_shared_list_takes_the_options_of_a_folder', async (t) => {
  const world = await (await start(t)).world({
    situation: {
      files: [
        { id: 1, name: 'Alpha.srt', shared_by: 'kim' },
        { id: 2, name: 'Tide.mp4', shared_by: 'kim' },
      ],
    },
  })
  const list = async (options) =>
    (await read(world, `/v2/files/list/items-shared-with-you?${options}`)).body
  assert.deepEqual(names(await list('sort_by=NAME_DESC')), ['Tide.mp4', 'Alpha.srt'])
  assert.deepEqual(names(await list('content_type=video/mp4')), ['Tide.mp4'])
  assert.deepEqual(names(await list('file_type=TEXT')), ['Alpha.srt'])
  assert.equal((await list('per_page=1&no_cursor=1')).cursor, null)
  const { cursor } = await list('per_page=1')
  const rest = await post(world, '/v2/files/list/continue', { cursor })
  assert.deepEqual(names(rest.body), ['Tide.mp4'])
})

test('own_files::a_world_can_have_no_files', async (t) => {
  const world = await (await start(t)).world({ situation: { files: [] } })
  assert.deepEqual(await namesIn(world, 0), [])
  // The control reply may leave the video out or say null.
  assert.equal(world.video ?? '', '')
})

test('own_files::history_knows_what_a_friend_shared', async (t) => {
  const world = await (await start(t)).world(situation())
  const { events } = (await read(world, '/v2/events/list')).body
  assert.equal(events.length, 2)
  assert.equal(events[0].type, 'file_shared')
  assert.equal(events[0].file_name, 'Tide.mp4')
  assert.equal(events[0].sharing_user_name, 'kim')
  assert.equal(events[1].type, 'transfer_completed')
  assert.equal(events[1].transfer_name, 'Dunes.mp4')
})

test('own_files::own_subtitles_have_a_language_and_a_text', async (t) => {
  const world = await (await start(t)).world(situation())
  const reply = (await read(world, '/v2/files/11/subtitles')).body
  const tracks = reply.subtitles
  assert.equal(tracks[0].language, 'English')
  assert.equal(tracks[1].language_code, 'tr')
  assert.notEqual(tracks[1].key, undefined)
  assert.equal(reply.default, tracks[1].key)
  const playlist = await text(world, '/v2/files/11/hls/media.m3u8?subtitle_key=all')
  for (const line of [
    'LANGUAGE="en",NAME="English - Dunes.en",AUTOSELECT=NO,DEFAULT=NO',
    'LANGUAGE="tr",NAME="Turkish - Dunes.tr",AUTOSELECT=YES,DEFAULT=YES',
    'LANGUAGE="zu",NAME="Zulu - Dunes.zu",AUTOSELECT=NO,DEFAULT=NO',
  ]) {
    assert.ok(playlist.includes(line), playlist)
  }
  const track = await text(world, '/v2/files/11/subtitles/download-13?format=webvtt')
  assert.ok(track.includes('Kum'), track)
})

// links

test('links::a_link_stays_until_its_owner_revokes_it', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  assert.deepEqual(await links(world), [])
  const created = await create(world, VIDEO)
  assert.equal(created.status, 200)
  const video = created.body.public_share
  assert.deepEqual(video, {
    created_at: '2030-01-01T12:00:00',
    expiration_date: '2030-01-03T12:00:00',
    id: 1,
    owner: { name: 'robin' },
    push_token: 'putemu-link-push-1',
    token: 'putemu-link-1',
    user_file: { file_type: 'VIDEO', id: VIDEO, name: 'Northbound (2019).mp4' },
  })
  const folder = await share(world, FILMS)
  assert.equal(folder.user_file.file_type, 'FOLDER')
  assert.deepEqual(await links(world), [video, folder])

  assert.equal(await revoke(world, video), 200)
  assert.equal(await revoke(world, video), 404)
  const again = await share(world, VIDEO)
  assert.notEqual(again.token, video.token)
  assert.deepEqual(await links(world), [folder, again])
})

test('links::an_app_finds_the_link_whose_reply_never_came', async (t) => {
  const world = await start(t)
  await world.fault(CREATE_LINK, 'hold_reply')
  // A bare connection, because not even the head of the reply may come.
  const socket = net.connect(world.port, '127.0.0.1')
  t.after(() => socket.destroy())
  const seen = []
  for (const event of ['data', 'end', 'error', 'close']) socket.on(event, () => seen.push(event))
  socket.write(
    `POST /v2/public_share/${VIDEO} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n`
    + `Authorization: Bearer ${world.token}\r\nConnection: close\r\n\r\n`,
  )
  await waitFor('the held reply', async () => ((await world.faults())[0]?.waiting === 1 ? true : undefined))
  await new Promise((resolve) => setTimeout(resolve, 100))
  assert.deepEqual(seen, [], 'the connection stays open and silent')
  socket.destroy()
  const found = await links(world)
  assert.equal(found.length, 1)
  assert.equal(found[0].user_file.id, VIDEO)
  assert.equal(await revoke(world, found[0]), 200)
  assert.deepEqual(await links(world), [])
})

test('links::a_link_follows_its_file', async (t) => {
  const world = await start(t)
  await create(world, VIDEO)
  await accepted(world, '/v2/files/rename', { file_id: VIDEO, name: 'New.mp4' })
  assert.equal((await links(world))[0].user_file.name, 'New.mp4')
  await accepted(world, '/v2/files/delete', { file_ids: String(VIDEO) })
  assert.deepEqual(await links(world), [])
})

test('links::only_a_file_or_folder_of_the_account_gets_a_link', async (t) => {
  const first = await start(t)
  const root = await create(first, 0)
  assert.equal(root.status, 400)
  assert.equal(root.body.error_type, 'PUBLIC_SHARE_FOLDER_ROOT_NOT_ALLOWED')
  assert.equal((await create(first, 999_999)).status, 404)
  assert.deepEqual(await links(first), [])

  const world = await first.world({})
  const own = (await share(world, VIDEO)).token
  assert.notEqual(own, (await share(first, VIDEO)).token)
  assert.equal((await links(first)).length, 1)
})

test('links::a_fault_can_break_the_link_of_one_file', async (t) => {
  const world = await start(t)
  const effect = { status: 503 }
  await world.fault(CREATE_LINK, effect, { file: VIDEO })
  assert.equal((await create(world, FILMS)).status, 200)
  assert.equal((await create(world, VIDEO)).status, 503)

  const refusal = await world.send('POST', '/_putemu/fault', {
    headers: bearer(world.secret),
    body: { operation: 'sharing.links.revoke', file: VIDEO, effect },
  })
  assert.equal(refusal.status, 400)
})

test('links::a_guest_sees_only_the_folder_that_the_link_opens', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  const link = await share(world, SHOWS)
  const token = linkToken(link)

  const page = await get(world, `/v2/public_share?id=${token}`)
  assert.equal(page.status, 200)
  assert.deepEqual(page.body.public_share, link)
  for (const secret of ['putemu-token', 'putemu-download-token']) {
    assert.ok(!JSON.stringify(page.body).includes(secret), secret)
  }

  const top = await get(world, `/v2/public_share/files/list?oauth_token=${token}`)
  assert.equal(top.status, 200)
  assert.deepEqual(names(top.body), ['Low Tide'])
  assert.equal(top.body.parent.id, SHOWS)
  assert.equal(top.body.parent.parent_id, null)

  const below = await get(
    world, `/v2/public_share/files/list?parent_id=${LOW_TIDE}&breadcrumbs=1&oauth_token=${token}`,
  )
  assert.equal(below.status, 200)
  assert.deepEqual(names(below.body), ['Low Tide – Episode 1.mp4', 'Low Tide – Episode 2.mp4'])
  assert.deepEqual(below.body.breadcrumbs, [[SHOWS, 'Shows']])
  assert.ok(!JSON.stringify(below.body).includes('Your Files'))

  const owner = (await read(world, `/v2/files/list?parent_id=${LOW_TIDE}`)).body
  assert.deepEqual(below.body.files, owner.files)

  const url = await get(world, `/v2/public_share/files/1003/url?oauth_token=${token}`)
  assert.equal(url.status, 200)
  assert.ok((await bytesOf(world, url.body.url)).equals(COUNTER))

  const folder = await get(world, `/v2/public_share/files/${SHOWS}/url?oauth_token=${token}`)
  assert.equal(folder.status, 400, 'a folder has no bytes')

  const file = await get(world, `/v2/public_share/files/list?parent_id=1003&oauth_token=${token}`)
  assert.equal(file.status, 200)
  assert.deepEqual(file.body.files, [])
  assert.equal(file.body.parent.id, 1003)

  for (const parent of [0, FILMS, VIDEO, 999_999]) {
    const path = `/v2/public_share/files/list?parent_id=${parent}&oauth_token=${token}`
    assert.equal((await get(world, path)).status, 404, String(parent))
  }
})

test('links::a_guest_plays_the_file_that_the_link_opens', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  const token = linkToken(await share(world, VIDEO))
  const query = `parent_id=${VIDEO}&breadcrumbs=1&codecs_parent=1&media_info_parent=1&`
    + 'mp4_status_parent=1&video_metadata_parent=1&stream_url_parent=1'
  const { status, body: list } = await get(world, `/v2/public_share/files/list?${query}&oauth_token=${token}`)
  assert.equal(status, 200)
  assert.deepEqual(list.files, [])
  assert.equal(list.parent.id, VIDEO)
  assert.equal(list.parent.parent_id, null)
  assert.deepEqual(list.breadcrumbs, [])
  assert.equal(list.parent.content_type_and_codecs, 'video/mp4; codecs="avc1.64001F, mp4a.40.2"')
  assert.equal(list.parent.video_metadata.width, 640)
  assert.ok(Array.isArray(list.parent.media_info.streams))
  assert.equal(list.parent.need_convert, false)
  assert.equal(list.parent.mp4_size, null)
  const stream = list.parent.stream_url
  assert.ok(stream.startsWith(world.url), stream)
  const body = JSON.stringify(list)
  assert.ok(!body.includes('download-token'), body)
  assert.ok(!body.includes('putemu-token'), body)

  const url = await get(world, `/v2/public_share/files/${VIDEO}/url?oauth_token=${token}`)
  assert.equal(url.status, 200)
  assert.equal(url.body.url, stream)
  assert.ok((await bytesOf(world, url.body.url)).equals(COUNTER))

  for (const id of [FILMS, 1003]) {
    const path = `/v2/public_share/files/${id}/url?oauth_token=${token}`
    assert.equal((await get(world, path)).status, 404, `${id} is not under the file`)
  }
})

test('links::a_record_identifies_the_guest_link', async (t) => {
  const world = await start(t, ['--record'])
  const token = linkToken(await share(world, FILMS))
  await get(world, `/v2/public_share?id=${token}`)
  await get(world, `/v2/public_share/files/list?oauth_token=${token}`)
  const records = await world.records()
  assert.equal(records[1].query.id, token)
  assert.equal(records[2].query.oauth_token, token)
})

test('links::a_guest_fault_can_target_one_file_in_a_folder', async (t) => {
  const world = await start(t)
  const token = linkToken(await share(world, FILMS))
  const url = (id) => get(world, `/v2/public_share/files/${id}/url?oauth_token=${token}`)
  for (const operation of ['sharing.public.url', 'sharing.public.stream']) {
    await world.fault(operation, { status: 503 }, { file: VIDEO, times: 1 })
  }
  const other = (await url(1002)).body
  assert.equal((await open(world, other.url)).status, 200)
  assert.equal((await url(VIDEO)).status, 503)
  const stream = (await url(VIDEO)).body.url
  assert.equal((await open(world, stream)).status, 503)
  assert.equal((await open(world, stream)).status, 200)
})

test('links::a_guest_cannot_download_a_lost_file', async (t) => {
  const world = await start(t, ['--situation', 'lost-file'])
  const token = linkToken(await share(world, VIDEO))
  const reply = await get(world, `/v2/public_share/files/${VIDEO}/url?oauth_token=${token}`)
  assert.equal(reply.status, 410)
})

test('links::expiry_and_revocation_end_guest_access_to_existing_urls', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  const link = await share(world, FILMS)
  const endpoints = async (shared) => {
    const token = linkToken(shared)
    const file = `/v2/public_share/files/${VIDEO}/url?oauth_token=${token}`
    const download = (await get(world, file)).body.url
    assert.equal(typeof download, 'string')
    return [
      `/v2/public_share?id=${token}`,
      `/v2/public_share/files/list?oauth_token=${token}`,
      file,
      download,
    ]
  }
  const statuses = async (urls) => {
    const found = []
    for (const url of urls) found.push((await open(world, url)).status)
    return found
  }
  const all = (status) => [status, status, status, status]

  const first = await endpoints(link)
  await world.at('2030-01-03T11:59:59Z')
  assert.deepEqual(await statuses(first), all(200))
  await world.at('2030-01-03T12:00:00Z')
  assert.deepEqual(await statuses(first), all(401))
  assert.deepEqual(await links(world), [link])
  assert.equal(await revoke(world, link), 200)

  const other = await share(world, FILMS)
  const otherUrls = await endpoints(other)
  const again = await share(world, FILMS)
  const urls = await endpoints(again)
  assert.deepEqual(await statuses(urls), all(200))
  assert.equal(await revoke(world, again), 200)
  assert.deepEqual(await statuses(urls), all(401))
  assert.deepEqual(await links(world), [other])
  assert.deepEqual(await statuses(otherUrls), all(200))
})

test('links::a_guest_token_opens_only_the_link', async (t) => {
  const world = await start(t)
  const token = linkToken(await share(world, VIDEO))
  for (const path of [
    `/v2/public_share/list?oauth_token=${token}`,
    `/v2/public_share/list?id=${token}`,
    `/v2/files/list?oauth_token=${token}`,
    `/v2/account/info?oauth_token=${token}`,
  ]) {
    assert.equal((await get(world, path)).status, 401, path)
  }
  for (const path of ['/v2/public_share', `/v2/public_share/files/list?parent_id=${VIDEO}`]) {
    assert.equal((await read(world, path)).status, 401, path)
  }

  const url = await answer(world.get(`/v2/public_share/files/${VIDEO}/url`, token))
  assert.equal(url.status, 200)
  assert.ok(url.body.url.includes(token))
})
