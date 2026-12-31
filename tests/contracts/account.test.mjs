// Account, config and initial situations.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

import { basic, bearer, DEADLINE, start } from './harness.mjs'

const TOKEN = 'putemu-token'
const SETTINGS = '/v2/account/settings'
const EVENTS = '/v2/events/list'
const CLIENTS = '/v2/oauth/clients/'
const GRANTS = '/v2/oauth/grants/'
const NEW_CODE = '/v2/oauth2/oob/code'
const LOGIN = '/v2/oauth2/authorizations/clients/7?client_secret=x&client_name=Web'
const GOOD = basic('robin', 'putemu-password').authorization
const CHANGED = basic('robin@example.com', 'new-password').authorization
const FORM = { ...bearer(TOKEN), 'content-type': 'application/x-www-form-urlencoded' }
const HLS = '/v2/files/1001/hls/media.m3u8'

/** Adds the token to the link, as a client does that cannot set a header. */
const signed = (path, token = TOKEN) => `${path}${path.includes('?') ? '&' : '?'}oauth_token=${token}`

const read = (world, path, token = world.token) => world.get(signed(path, token), null)

const onDay = (world, time) => world.at(`2030-01-01T${time}Z`)

async function login(world, authorization) {
  const { status, json } = await world.send('PUT', LOGIN, { headers: { authorization } })
  return { status, token: json?.access_token ?? '' }
}

async function scope(world, token) {
  const reply = await read(world, '/v2/oauth2/validate', token)
  return reply.json?.token_scope ?? null
}

/** Runs a command against the running emulator, with the same private home. */
function run(world, args) {
  const { folder } = world.emulator
  return new Promise((resolve, reject) => {
    const child = spawn(process.env.PUTEMU || process.env.PUTILATOR, ['--json', '--port', String(world.port), ...args], {
      cwd: folder,
      env: { HOME: folder, XDG_CACHE_HOME: join(folder, 'cache'), TMPDIR: folder },
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: DEADLINE,
      killSignal: 'SIGKILL',
    })
    let stdout = ''
    let stderr = ''
    child.stdout.setEncoding('utf8').on('data', (text) => { stdout += text })
    child.stderr.setEncoding('utf8').on('data', (text) => { stderr += text })
    child.once('error', reject)
    child.once('close', (code, signal) => {
      if (signal) reject(new Error(`${args[0]} ended with ${signal}`))
      else resolve({ code, stdout, stderr })
    })
  })
}

/** Every byte that comes back until the connection ends. A reset is a failure. */
function raw(world, request) {
  return new Promise((resolve, reject) => {
    const socket = net.connect({ host: '127.0.0.1', port: world.port, allowHalfOpen: true })
    const chunks = []
    socket.setTimeout(DEADLINE, () => socket.destroy(new Error('the connection is silent')))
    socket.on('error', reject)
    socket.on('data', (chunk) => chunks.push(chunk))
    socket.on('end', () => {
      socket.end()
      resolve(Buffer.concat(chunks))
    })
    socket.write(request)
  })
}

test('account::rejects_an_invalid_callback_without_changing_settings', async (t) => {
  const world = await start(t)
  const valid = { callback_url: 'https://example.com/done', dark_theme: false }
  assert.equal((await world.post(SETTINGS, valid)).status, 200)
  const before = (await read(world, SETTINGS)).json
  assert.equal(before.settings.callback_url, valid.callback_url)

  const error = await world.post(SETTINGS, { callback_url: 'not-a-url', dark_theme: true })
  assert.deepEqual([error.status, error.json.error_type], [400, 'INVALID_CALLBACK_URL'])
  assert.deepEqual((await read(world, SETTINGS)).json, before)

  assert.equal((await world.post(SETTINGS, { callback_url: '' })).status, 200)
  assert.equal((await read(world, SETTINGS)).json.settings.callback_url, '')
})

test('account::signs_in_with_the_one_password', async (t) => {
  const world = await start(t)
  const { status, token } = await login(world, GOOD)
  assert.deepEqual([status, await scope(world, token)], [200, 'default'])
  for (const wrong of [CHANGED, 'Basic !', 'Basic cm9iaW4=', 'Bearer putemu-token']) {
    assert.equal((await login(world, wrong)).status, 401, wrong)
  }
})

test('account::asks_for_a_code_after_two_factor_is_on', async (t) => {
  const world = await start(t)
  const settings = async (enable, code) => {
    const { status, json } = await world.post(SETTINGS, { two_factor_enabled: { enable, code } }, TOKEN)
    return [status, json?.error_type]
  }
  const plain = async (enabled) =>
    (await world.post(SETTINGS, { two_factor_enabled: enabled, dark_theme: true }, TOKEN)).status

  assert.deepEqual([await plain(false), await plain(true)], [200, 501])
  const sent = await world.send('POST', SETTINGS, { headers: FORM, body: 'two_factor_enabled=1' })
  assert.equal(sent.status, 501)
  assert.equal((await read(world, SETTINGS, TOKEN)).json.settings.dark_theme, true)
  assert.deepEqual(await settings(true, '000000'), [400, 'invalid_code'])
  assert.equal((await settings(true, '123456'))[0], 200)

  const { token: half } = await login(world, GOOD)
  assert.equal(await scope(world, half), 'two_factor')
  assert.equal((await read(world, '/v2/files/list', half)).json.error_type, 'invalid_scope')
  assert.equal((await read(world, '/v2/files/1001/stream', half)).status, 401)

  const verify = (token, code) => world.post('/v2/two_factor/verify/totp', { code }, token)
  assert.equal((await verify(half, '000000')).json.error_type, 'invalid_code')

  const codes = async (method, path) => {
    const reply = await world.send(method, `/v2/two_factor/recovery_codes${path}`, { headers: bearer(TOKEN) })
    const list = reply.json.recovery_codes.codes
    assert.ok(Array.isArray(list))
    return list
  }
  const old = await codes('GET', '')
  const fresh = await codes('POST', '/refresh')
  assert.notDeepEqual(old, fresh)
  assert.deepEqual(await codes('GET', ''), fresh)
  assert.ok(fresh.length > 0, 'there are no recovery codes to try')

  for (const [place, { code }] of fresh.entries()) {
    const first = await login(world, GOOD)
    assert.deepEqual([code.length, code.indexOf('-')], [9, 4])
    assert.equal((await codes('GET', ''))[place].used_at ?? null, null)
    assert.equal((await verify(first.token, code)).status, 200, code)
    assert.equal(typeof (await codes('GET', ''))[place].used_at, 'string')

    const second = await login(world, GOOD)
    const before = old[place].code
    assert.equal(typeof before, 'string')
    for (const wrong of [code, before, 'aaaa-bbbb']) {
      const reply = await verify(second.token, wrong)
      assert.deepEqual([reply.status, reply.json.error_type], [400, 'code_not_found'], wrong)
    }
  }

  const { status, json } = await verify(half, '123456')
  assert.equal(status, 200)
  assert.equal(typeof json.token, 'string')
  assert.equal(await scope(world, json.token), 'default')
  assert.equal(await scope(world, half), null)
})

test('account::a_new_password_signs_in_and_signs_others_out', async (t) => {
  const world = await start(t)
  const forgot = async (mail) =>
    (await world.post('/v2/registration/password/forgot', { mail }, null)).status
  assert.deepEqual([await forgot('kim@example.com'), await forgot('robin@example.com')], [200, 200])

  const reset = (key) =>
    world.post('/v2/registration/password/reset', { key, password: 'new-password' }, null)
  assert.equal((await reset('nope')).json.error_type, 'INVALID_PASSWORD_RESET_KEY')
  const token = (await reset('putemu-reset-key')).json.access_token
  assert.equal(typeof token, 'string')
  assert.deepEqual([(await login(world, GOOD)).status, (await login(world, CHANGED)).status], [401, 200])

  assert.equal((await world.post('/v2/oauth/clients/delete-all', {}, token)).status, 200)
  assert.equal(await scope(world, token), 'default')
  assert.equal(await scope(world, TOKEN), null)
})

test('account::lists_and_ends_sessions', async (t) => {
  const world = await start(t)
  const { code } = (await world.get(`${NEW_CODE}?app_id=9&client_name=TV`, null)).json
  const linked = (await world.post(NEW_CODE, { code }, TOKEN)).json
  assert.deepEqual([linked.app.id, linked.app.name], [9, 'TV'])

  const ids = async (path, list) => (await read(world, path, TOKEN)).json[list].map((item) => item.id)
  const clients = () => ids(CLIENTS, 'clients')
  const apps = () => ids(GRANTS, 'apps')
  assert.deepEqual([await clients(), await apps()], [[1, 2], [1, 9]])

  await world.at('2030-03-04T05:06:07Z')
  const { token: other } = await login(world, GOOD)
  const revoke = async (path) => (await world.post(path, {}, TOKEN)).status
  const sessions = (await read(world, CLIENTS, TOKEN)).json.clients
  assert.equal(sessions[2].created_at, '2030-03-04T05:06:07')
  assert.equal(sessions[0].last_used_at, '2030-03-04T05:06:07')
  assert.equal(sessions[1].last_used_at ?? null, null)

  assert.equal(await revoke('/v2/oauth/clients/3/delete'), 200)
  assert.equal(await scope(world, other), null)
  assert.equal(await revoke('/v2/oauth/grants/9/delete'), 200)
  assert.deepEqual([await clients(), await apps()], [[1], [1]])
  const { token: late } = await login(world, GOOD)
  assert.equal(await revoke('/v2/oauth/grants/logout'), 200)
  assert.equal(await scope(world, TOKEN), null)

  await world.reset()
  assert.equal(await scope(world, late), null)
  assert.equal(await scope(world, TOKEN), 'default')
})

test('account::an_invalid_history_flag_does_not_erase_events', async (t) => {
  const world = await start(t)
  const history = async () => (await read(world, EVENTS)).json
  const original = await history()
  const save = (body) => world.send('POST', SETTINGS, { headers: FORM, body })

  const error = await save('history_enabled=typo')
  assert.equal(error.status, 400)
  assert.equal(error.json.error_type, 'INVALID_VALUE')
  assert.equal((await read(world, SETTINGS)).json.settings.history_enabled, true)
  assert.deepEqual(await history(), original)

  assert.equal((await save('history_enabled=0')).status, 200)
  assert.deepEqual((await history()).events, [])
})

test('account::history_pages_survive_removing_the_boundary_event', async (t) => {
  const world = await start(t)
  await onDay(world, '10:00:00')
  const finishTransfer = async (time) => {
    const added = await world.post('/v2/transfers/add', { url: 'https://example.com/film.mp4' })
    assert.equal(added.status, 200)
    await onDay(world, time)
  }
  const page = async (query) => {
    const { status, json } = await read(world, `${EVENTS}?${query}`)
    assert.equal(status, 200)
    return [json.events.map((event) => event.id), json.has_more]
  }
  assert.deepEqual(await page('per_page=2'), [[3, 2], true])
  assert.deepEqual(await page('before=2&per_page=1'), [[1], false])

  assert.equal((await world.post('/v2/events/delete/2', {})).status, 200)
  assert.deepEqual(await page('before=2&per_page=1'), [[1], false])
  assert.deepEqual(await page('per_page=2'), [[3, 1], false])

  assert.equal((await world.post('/v2/events/delete/3', {})).status, 200)
  await finishTransfer('10:00:14')
  assert.deepEqual(await page('per_page=2'), [[4, 1], false])
  assert.deepEqual(await page('before=3'), [[1], false])

  const cleared = await world.post('/v2/events/delete', {})
  assert.equal(cleared.status, 200)
  assert.equal(cleared.json.success, 'OK')
  assert.deepEqual(await page('per_page=2'), [[], false])
  await finishTransfer('10:00:28')
  assert.deepEqual(await page('per_page=2'), [[5], false])
  assert.deepEqual(await page('before=4'), [[], false])
})

test('account::clears_only_what_the_client_names', async (t) => {
  const world = await start(t)
  const count = async (path, list) => {
    const items = (await read(world, path, TOKEN)).json[list]
    assert.ok(Array.isArray(items), list)
    return items.length
  }
  const counts = async () => [
    await count(EVENTS, 'events'),
    await count('/v2/files/list', 'files'),
    await count('/v2/friends/list', 'friends'),
  ]
  assert.deepEqual(await counts(), [3, 2, 1])
  assert.equal((await world.post('/v2/events/delete/2', {}, TOKEN)).json.success, 'OK')
  assert.deepEqual(await counts(), [2, 2, 1])
  await world.post('/v2/account/clear', { history: true, files: false }, TOKEN)
  assert.deepEqual(await counts(), [0, 2, 1])
  await world.post('/v2/account/clear', { files: true, friends: true, trash: true }, TOKEN)
  assert.deepEqual(await counts(), [0, 0, 0])
})

test('account::refuses_a_setting_that_it_would_drop', async (t) => {
  const world = await start(t)
  const save = (body) => world.post(SETTINGS, body, TOKEN)
  const theme = async () => (await read(world, SETTINGS, TOKEN)).json.settings.dark_theme
  for (const name of ['username', 'mail', 'password', 'current_password', 'nope']) {
    const { status, json } = await save({ [name]: 'x', dark_theme: true })
    assert.deepEqual([status, await theme()], [501, false], name)
    assert.ok(json.error_message.includes(name), json.error_message)
  }
  for (const [percent, status] of [[0, 200], [100, 200], [101, 400]]) {
    assert.equal((await save({ played_threshold_percent: percent })).status, status, String(percent))
  }
  const payment = (await read(world, '/v2/payment/info', TOKEN)).json
  for (const name of ['extend_30', 'extend_365', 'pending_bitpay']) {
    assert.equal(payment[name] ?? null, null, name)
  }
})

test('account::a_code_gives_its_token_once_also_when_the_reply_gets_lost', async (t) => {
  const world = await start(t, ['--approve-codes'])
  const newCode = async () => {
    const { code } = (await world.get(`${NEW_CODE}?app_id=1`, null)).json
    assert.equal(typeof code, 'string')
    return `${NEW_CODE}/${code}`
  }
  const kept = await newCode()
  assert.equal(typeof (await world.get(kept, null)).json.oauth_token, 'string')
  assert.equal((await world.get(kept, null)).status, 404)

  const lost = await newCode()
  await world.fault('auth.code.check', 'lose_reply', { times: 1 })
  const reply = await raw(world, `GET ${lost} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`)
  assert.equal(reply.length, 0)
  assert.equal((await world.get(lost, null)).status, 404)
})

test('account::a_code_ends_after_an_hour', async (t) => {
  const world = await start(t)
  await onDay(world, '12:00:00')
  const { code } = (await world.get(`${NEW_CODE}?app_id=1`, null)).json
  assert.equal(typeof code, 'string')
  const check = `${NEW_CODE}/${code}`
  await onDay(world, '12:59:59')
  assert.equal((await world.get(check, null)).status, 200)
  await onDay(world, '13:00:00')
  assert.equal((await world.get(check, null)).status, 404)
  assert.notEqual((await run(world, ['approve', code])).code, 0)
})

test('account::a_code_needs_an_app', async (t) => {
  const world = await start(t)
  for (const app of ['', '?app_id=0', '?app_id=tv']) {
    assert.equal((await world.get(`${NEW_CODE}${app}`, null)).status, 400, app)
  }
})

test('config::saves_the_whole_config', async (t) => {
  const world = await start(t)
  const save = async (body) =>
    (await world.send('PUT', '/v2/config', { headers: bearer(TOKEN), body })).status
  assert.equal(await save('{"config":{"theme":"dark"}}'), 200)
  assert.equal(await save('{"config":"dark"}'), 400)
  assert.equal(await save(JSON.stringify({ config: { theme: 'x'.repeat(100_000) } })), 413)
  assert.deepEqual((await read(world, '/v2/config')).json.config, { theme: 'dark' })
  assert.equal((await read(world, '/v2/config/theme')).json.value, 'dark')

  await read(world, '/v2/config?ids=99')
  const { stdout } = await run(world, ['log'])
  const log = stdout.trimEnd().split('\n').map((line) => JSON.parse(line))
  assert.deepEqual(log.at(-1).unknown_options, ['ids'])
})

const info = async (world) => (await read(world, '/v2/account/info')).json.info
const status = async (world, path) => (await read(world, path)).status

test('situations::an_expired_account_loses_its_files_soon', async (t) => {
  const first = await start(t, ['--situation', 'expired-account'])
  await first.at('2026-01-05T12:00:00Z')
  const expired = await info(first)
  assert.equal(expired.account_status, 'inactive')
  assert.equal(expired.account_active, false)
  assert.equal(expired.files_will_be_deleted_at, '2026-01-28T12:00:00')

  const normal = await info(await first.world())
  assert.equal(normal.account_status, 'active')
  assert.equal(normal.account_active, true)
  assert.equal(normal.files_will_be_deleted_at ?? null, null)
})

test('situations::a_lost_file_shows_in_lists_but_has_no_content', async (t) => {
  const world = await (await start(t)).world({ situation: 'lost-file' })
  const { files } = (await read(world, '/v2/files/list?parent_id=101')).json
  assert.ok(files.some((file) => file.id === 1001), JSON.stringify(files))
  for (const path of [
    HLS,
    '/v2/files/1001/stream',
    '/stream/1001',
    '/hls/playlist/video-1001/index-v1-a1.m3u8',
    '/hls/playlist/video-1001/iframes-v1-a1.m3u8',
    '/hls/playlist/audio-1001/index-a1.m3u8',
    '/hls/playlist/audio-1001/index-a2.m3u8',
    '/hls/stream-audio/audio-1001/seg-1-a1.ts',
  ]) {
    const error = await read(world, path)
    assert.equal(error.status, 410, path)
    assert.equal(error.json.error_type, 'FILE_LOST', path)
    assert.equal(error.json.extra.file_id, 1001, path)
  }
})

test('situations::one_503_comes_back_after_a_reset', async (t) => {
  const world = await (await start(t)).world({ situation: 'one-503' })
  for (let round = 0; round < 2; round += 1) {
    assert.deepEqual([await status(world, HLS), await status(world, HLS)], [503, 200])
    await world.reset()
  }
})

test('situations::a_situation_comes_from_a_file_or_from_a_test', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-situation-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  const file = join(folder, 'situation.json')
  writeFileSync(file, '{"lost_files": [1001]}')
  const first = await start(t, ['--situation', file])
  rmSync(file)
  assert.equal(await status(first, HLS), 410)

  const world = await first.world({ situation: { account: { status: 'stranger' } } })
  assert.equal((await info(world)).account_status, 'stranger')
  assert.equal(await status(world, HLS), 200)

  // A request must not open a file, also when the emulator's own folder has one by that name.
  writeFileSync(join(first.emulator.folder, 'Cargo.toml'), '{"lost_files": [1001]}')
  for (const [situation, reason] of [
    ['nothing', 'expired-account, lost-file, multi-audio, one-503'],
    ['Cargo.toml', 'is not a file or a situation'],
    [{ lost_file: [1001] }, 'unknown field'],
  ]) {
    const error = await first.send('POST', '/_putemu/world', {
      headers: bearer(first.secret), body: { situation },
    })
    assert.equal(error.status, 400, String(error.bytes))
    assert.ok(error.json.error.includes(reason), error.json.error)
  }
})
