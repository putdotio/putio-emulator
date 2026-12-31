import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

import { basic, bearer, refused, start, VIDEO, waitFor } from './harness.mjs'

const CONTROLS = [
  ['GET', 'log'],
  ['GET', 'records'],
  ['GET', 'fault'],
  ['POST', 'world', {}],
  ['POST', 'approve', { code: 'ABCDEF' }],
  ['POST', 'fault', { operation: 'files.list', effect: { status: 503 } }],
  ['POST', 'fault/release', { operation: 'files.list' }],
  ['POST', 'fault/clear'],
  ['POST', 'links/expire'],
  ['POST', 'clock', { now: '2031-01-01T00:00:00Z' }],
  ['POST', 'reset'],
  ['POST', 'close'],
  ['GET', 'nothing'],
]

const filesUnder = (folder) =>
  readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name))

const keepsSecret = (secret) => (path) => readFileSync(path, 'utf8').includes(secret)

test('a control without the secret changes nothing and tells nothing', async (t) => {
  // The second world can close, so a close that slips through shows.
  const first = await start(t)
  const world = await first.world({ record: true })
  await world.at('2030-01-01T12:00:00Z')
  await world.beginPosition(30).done
  await world.fault('files.next', { status: 503 })
  const view = async () => ({
    log: await world.log(),
    faults: await world.faults(),
    records: await world.records(),
  })
  const before = await view()

  const { secret } = world
  const denied = [
    ['no header', {}],
    ['a wrong secret', bearer('0'.repeat(secret.length))],
    ['a part of the secret', bearer(secret.slice(0, -1))],
    ['more than the secret', bearer(`${secret}0`)],
    ['the account token', bearer(world.token)],
    ['no scheme', { authorization: secret }],
    ['a basic header', basic('putemu', secret)],
    ['a local page with the secret', { ...bearer(secret), origin: 'http://localhost:5173' }],
    ['its own page with the secret', { ...bearer(secret), origin: world.url }],
  ]
  for (const [method, name, body] of CONTROLS) {
    for (const [why, headers] of denied) {
      const reply = await world.send(method, `/_putemu/${name}`, { headers, body })
      assert.equal(reply.status, 403, `${method} ${name} with ${why}`)
      assert.deepEqual(reply.json, { error: 'not allowed' })
      assert.equal(reply.headers['access-control-allow-origin'], undefined)
    }
    const query = `/_putemu/${name}?secret=${secret}&oauth_token=${secret}`
    assert.equal((await world.send(method, query, { body })).status, 403, `${method} ${name} by query`)
  }

  assert.deepEqual(await view(), before)
  assert.equal(await world.position(), 30)
  assert.equal((await world.get(world.path(world.video), null)).status, 200, 'no link expired')
  const link = await world.share(VIDEO)
  assert.equal(link.created_at, '2030-01-01T12:00:00', 'the clock did not move')
})

test('a page or a host from elsewhere never reaches a control', async (t) => {
  const world = await start(t)
  await world.beginPosition(30).done
  for (const foreign of [
    { origin: 'https://example.com' },
    { origin: 'null' },
    { referer: 'https://example.com/' },
    { host: 'example.com' },
    { host: 'localhost.example.com' },
    { 'sec-fetch-site': 'cross-site' },
  ]) {
    const headers = { ...bearer(world.secret), ...foreign }
    for (const [method, name] of [['POST', 'reset'], ['GET', 'log'], ['OPTIONS', 'reset']]) {
      const reply = await world.send(method, `/_putemu/${name}`, { headers })
      refused(reply, 403, 'PUTEMU_FOREIGN_REQUEST')
      assert.equal(reply.headers['access-control-allow-origin'], undefined)
    }
  }
  const preflight = await world.send('OPTIONS', '/_putemu/reset', {
    headers: { origin: 'http://localhost:5173', 'access-control-request-method': 'POST' },
  })
  assert.equal(preflight.status, 403)
  assert.equal(preflight.headers['access-control-allow-origin'], undefined)
  assert.equal(await world.position(), 30)
})

test('a control with a mistake changes nothing', async (t) => {
  const world = await start(t)
  const fault = { operation: 'files.list', effect: { status: 503 } }
  for (const [method, name, body] of [
    ['GET', 'nothing'],
    ['GET', 'reset'],
    ['GET', 'records'],
    ['POST', 'close'],
    ['POST', 'clock', { now: 'later' }],
    ['POST', 'clock', {}],
    ['POST', 'approve', { code: 'NOPE' }],
    ['POST', 'fault', '{'],
    ['POST', 'fault', { ...fault, operation: 'files.nope' }],
    ['POST', 'fault', { ...fault, effect: { status: 200 } }],
    ['POST', 'fault', { ...fault, tmies: 1 }],
    ['POST', 'world', { situation: 'nope' }],
    ['POST', 'world', { nope: true }],
  ]) {
    const reply = await world.send(method, `/_putemu/${name}`, { headers: bearer(world.secret), body })
    assert.equal(reply.status, 400, `${method} ${name}: ${reply.bytes}`)
    assert.equal(typeof reply.json.error, 'string')
    assert.ok(!reply.bytes.includes(world.secret))
  }
  assert.deepEqual(await world.faults(), [])
  assert.equal((await world.get('/v2/files/list')).status, 200)
})

test('close ends one world and leaves the first', async (t) => {
  const first = await start(t)
  const second = await first.world()
  const holding = filesUnder(first.emulator.folder).filter(keepsSecret(first.secret))
  await second.control('POST', 'close')
  await assert.rejects(second.get('/v2/files/list'), { code: 'ECONNREFUSED' })
  assert.equal((await first.get('/v2/files/list')).status, 200)
  const left = filesUnder(first.emulator.folder).filter(keepsSecret(first.secret))
  assert.equal(left.length, holding.length - 1)
})

test('the secret stays in private files that go away', { skip: process.platform === 'win32' }, async (t) => {
  const world = await start(t)
  await world.world()
  const { folder } = world.emulator
  const holding = filesUnder(folder).filter(keepsSecret(world.secret))
  assert.equal(holding.length, 2, 'one for each world')
  for (const path of holding) assert.equal(statSync(path).mode & 0o777, 0o600, path)

  const end = await world.emulator.stop()
  assert.deepEqual([end.code, end.signal], [0, null])
  assert.deepEqual(filesUnder(folder).filter(keepsSecret(world.secret)), [])
})

test('records and logs hide tokens from elsewhere', async (t) => {
  const world = await start(t, ['--record'])
  const real = 'synthetic-foreign-token'
  const form = { 'content-type': 'application/x-www-form-urlencoded' }
  const list = '/v2/files/list'
  const schemes = [
    [`Bearer ${real}`, 'Bearer unknown'],
    [`token ${real}`, 'token unknown'],
    [`Basic ${real}`, 'Basic unknown'],
    [`Digest ${real}`, 'unknown'],
    [real, 'unknown'],
    [`${real} x`, 'unknown'],
    [`Bearer ${world.secret}`, 'Bearer unknown'],
  ]
  for (const [authorization] of schemes) {
    await world.send('GET', `${list}?oauth_token=${real}`, { headers: { authorization } })
  }
  await world.send('POST', list, {
    body: {
      oauth_token: real,
      access_token: [real],
      deep: [{ oauth_token: real, access_token: world.token }],
      text: JSON.stringify({ oauth_token: real }),
      escaped: `{"\\u006fauth_token":"${real}"}`,
      link: `https://example.com/?oauth_token=${real}`,
    },
  })
  await world.send('POST', list, { headers: form, body: `oauth_token=${real}&access_token=${world.token}` })
  await world.get(`/v2/public_share?id=${real}`, null)
  await world.get(`/v2/nothing?oauth_token=${real}`, null)

  const records = await world.records()
  assert.equal(records.length, schemes.length + 4)
  const text = JSON.stringify(records)
  assert.ok(!text.includes(real), 'a record shows a foreign token')
  assert.ok(!text.includes(world.secret), 'a record shows the control secret')
  schemes.forEach(([, shown], place) => {
    assert.equal(records[place].authorization, shown)
    assert.equal(records[place].query.oauth_token, 'unknown')
  })
  const [body, fields, share] = records.slice(schemes.length)
  assert.deepEqual(body.json.deep, [{ oauth_token: 'unknown', access_token: world.token }])
  assert.deepEqual(fields.form, { oauth_token: 'unknown', access_token: world.token })
  assert.equal(share.query.id, 'unknown')
})

test('the log and the output show no token, password, code or option value', async (t) => {
  const world = await start(t, ['--record'])
  const password = 'synthetic-wrong-password'
  const value = 'synthetic-option-value'
  const link = await world.share(VIDEO)
  const code = (await world.get('/v2/oauth2/oob/code?app_id=7', null)).json.code
  const requests = [
    () => world.get(`/v2/files/list?oauth_token=${world.token}&nope=${value}`, null),
    () => world.send('PUT', '/v2/oauth2/authorizations/clients/7', { headers: basic('robin', password) }),
    () => world.post('/v2/registration/password/reset', { key: value, password }, null),
    () => world.get(`/v2/oauth2/oob/code/${code}`, null),
    () => world.get(`/v2/public_share?id=${link.token}`, null),
    () => world.get(`/v2/public_share/files/${VIDEO}/url?oauth_token=${link.token}`, null),
    () => world.get(world.path(world.video), null),
    () => world.get('/v2/files/list', world.secret),
  ]
  for (const request of requests) await request()

  const log = await world.log()
  assert.equal(log.length, requests.length + 2)
  assert.deepEqual(log[2].unknown_options, ['nope'], 'the name shows, its value does not')
  const { emulator } = world
  // The first line says how to use the world. The others are the requests.
  const lines = await waitFor('a line for each request', () => {
    const all = emulator.stdout.split('\n').slice(1, -1)
    return all.length >= log.length ? all : undefined
  })
  assert.equal(lines.length, log.length)
  const downloadToken = new URL(world.video).searchParams.get('oauth_token')
  const encoded = basic('robin', password).authorization.slice('Basic '.length)
  for (const [place, text] of [
    ['the log', JSON.stringify(log)], ['stdout', lines.join('\n')], ['stderr', emulator.stderr],
  ]) {
    for (const hidden of [
      world.token, world.secret, downloadToken, link.token, code, password, encoded, value,
    ]) assert.ok(!text.includes(hidden), `${place} shows ${hidden}`)
  }

  // The contract says that a record keeps other fields as sent, also passwords.
  const reset = (await world.records()).find((record) => record.path === '/v2/registration/password/reset')
  assert.equal(reset.form.password, password)
})

test('a reset ends records, and a world records only when asked', async (t) => {
  const world = await start(t, ['--record'])
  await world.get('/v2/files/list')
  assert.equal((await world.records()).length, 1)
  await world.reset()
  assert.deepEqual([await world.records(), await world.log()], [[], []])

  const silent = await world.world()
  const reply = await silent.send('GET', '/_putemu/records', { headers: bearer(silent.secret) })
  assert.equal(reply.status, 400)
})

test.todo('gap: an unknown path is logged as sent, so a token inside a path segment is not hidden')
test.todo('gap: a record hides only oauth_token, access_token, Authorization and the public_share id; other names show as sent')
test.todo('gap: comparing the secret in constant time cannot be shown from outside')
test.todo('gap: no test here proves that the binary opens no outgoing connection; run it in a network namespace for that')
