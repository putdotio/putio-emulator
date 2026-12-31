import assert from 'node:assert/strict'
import { test } from 'node:test'

import { basic, bearer, refused, start, VIDEO, waitFor } from './harness.mjs'

const PASSWORD = 'putemu-password'
const LIST = '/v2/files/list'

const login = (world, user, password) =>
  world.send('PUT', '/v2/oauth2/authorizations/clients/7?client_name=Contract', { headers: basic(user, password) })

async function deviceCode(world) {
  const reply = await world.get('/v2/oauth2/oob/code?app_id=7&client_name=TV', null)
  assert.equal(reply.status, 200)
  assert.match(reply.json.code, /^[A-Z]{6}$/)
  return reply.json.code
}

const checkCode = (world, code) => world.get(`/v2/oauth2/oob/code/${code}`, null)

test('only a known token opens the account', async (t) => {
  const world = await start(t)
  assert.equal(world.token, 'putemu-token')

  refused(await world.get(LIST, null), 401, 'Unauthorized')
  for (const token of ['nope', '', `${world.token}x`, world.token.toUpperCase(), world.secret]) {
    refused(await world.get(LIST, token), 401, 'Unauthorized')
    assert.equal(await world.scope(token), null)
  }
  refused(await world.post(`/v2/files/${VIDEO}/start-from/set`, { time: 30 }, 'nope'), 401, 'Unauthorized')
  assert.equal(await world.position(), 0)

  for (const scheme of ['Bearer', 'bearer', 'token']) {
    const headers = { authorization: `${scheme} ${world.token}` }
    assert.equal((await world.send('GET', LIST, { headers })).status, 200, scheme)
  }
  assert.equal((await world.get(`${LIST}?oauth_token=${world.token}`, null)).status, 200)
  // A good token in the query does not rescue a bad one in the header.
  refused(await world.get(`${LIST}?oauth_token=${world.token}`, 'nope'), 401, 'Unauthorized')
})

test('a token opens only its own world', async (t) => {
  const first = await start(t)
  const second = await first.world()
  assert.notEqual(second.token, first.token)
  for (const [world, stranger] of [[first, second], [second, first]]) {
    assert.equal((await world.get(LIST)).status, 200)
    refused(await world.get(LIST, stranger.token), 401, 'Unauthorized')
  }
  await second.post(`/v2/files/${VIDEO}/start-from/set`, { time: 30 })
  assert.deepEqual([await first.position(), await second.position()], [0, 30])
  await first.reset()
  assert.equal(await second.position(), 30)
})

test('a download token opens content and nothing else', async (t) => {
  const world = await start(t)
  const info = await world.get('/v2/account/info?download_token=1')
  const token = info.json.info.download_token
  assert.notEqual(token, world.token)

  const stream = await world.get(`/v2/files/${VIDEO}/stream`, token)
  assert.equal(stream.status, 302)
  assert.equal((await world.get(world.path(stream.headers.location), null)).status, 200)

  refused(await world.get(LIST, token), 401, 'invalid_scope')
  refused(await world.get('/v2/account/info', token), 401, 'invalid_scope')
  refused(await world.post(`/v2/files/${VIDEO}/start-from/set`, { time: 30 }, token), 401, 'invalid_scope')
  refused(await world.get('/v2/public_share', token), 401, 'invalid_scope')
  assert.equal(await world.scope(token), null)
  assert.equal(await world.position(), 0)
})

test('a device code gives one token, once, and only after approval', async (t) => {
  const world = await start(t)
  const code = await deviceCode(world)
  const other = await deviceCode(world)
  assert.notEqual(code, other)
  assert.equal((await checkCode(world, code)).json.oauth_token, null)

  const link = (token) => world.post('/v2/oauth2/oob/code', { code }, token)
  refused(await link(null), 401, 'Unauthorized')
  assert.equal((await checkCode(world, code)).json.oauth_token, null, 'nobody approved it')

  await world.control('POST', 'approve', { code })
  const token = (await checkCode(world, code)).json.oauth_token
  assert.equal(await world.scope(token), 'default')
  assert.equal((await world.get(LIST, token)).status, 200)
  refused(await checkCode(world, code), 404, 'NotFound')
  assert.equal((await checkCode(world, other)).json.oauth_token, null, 'the other device still waits')

  await world.reset()
  refused(await world.get(LIST, token), 401, 'Unauthorized')
  refused(await checkCode(world, other), 404, 'NotFound')
})

test('a device code ends after exactly one hour', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  const early = await deviceCode(world)
  const late = await deviceCode(world)
  const approved = await deviceCode(world)
  await world.control('POST', 'approve', { code: approved })

  await world.at('2030-01-01T12:59:59Z')
  await world.control('POST', 'approve', { code: early })
  assert.equal(await world.scope((await checkCode(world, early)).json.oauth_token), 'default')

  await world.at('2030-01-01T13:00:00Z')
  refused(await checkCode(world, late), 404, 'NotFound')
  refused(await checkCode(world, approved), 404, 'NotFound')
  const reply = await world.send('POST', '/_putemu/approve', {
    headers: bearer(world.secret), body: { code: late },
  })
  assert.equal(reply.status, 400)
  refused(await world.post('/v2/oauth2/oob/code', { code: late }), 404, 'NotFound')
})

test('a password signs in only when both parts are right', async (t) => {
  const world = await start(t)
  for (const [user, password] of [['robin', 'nope'], ['kim', PASSWORD], ['', PASSWORD], ['robin', '']]) {
    const reply = await login(world, user, password)
    refused(reply, 401, 'Unauthorized')
    assert.equal(reply.json.access_token, undefined)
  }
  for (const headers of [{}, { authorization: 'Basic !' }, bearer(world.token)]) {
    refused(await world.send('PUT', '/v2/oauth2/authorizations/clients/7', { headers }), 401, 'Unauthorized')
  }
  const sessions = async () => (await world.get('/v2/oauth/clients')).json.clients.length
  assert.equal(await sessions(), 1, 'a refused login leaves no session')
  for (const user of ['robin', 'robin@example.com']) {
    const reply = await login(world, user, PASSWORD)
    assert.equal(reply.status, 200)
    assert.equal(await world.scope(reply.json.access_token), 'default')
  }
  assert.equal(await sessions(), 3)
})

test('a password alone opens nothing when two-factor is on', async (t) => {
  const world = await start(t)
  const enable = (code) => world.post('/v2/account/settings', { two_factor_enabled: { enable: true, code } })
  refused(await enable('000000'), 400, 'invalid_code')
  assert.equal((await enable('123456')).status, 200)

  const half = (await login(world, 'robin', PASSWORD)).json.access_token
  assert.equal(await world.scope(half), 'two_factor')
  for (const path of [LIST, '/v2/account/info', '/v2/two_factor/recovery_codes', `/v2/files/${VIDEO}/stream`]) {
    refused(await world.get(path, half), 401, 'invalid_scope')
  }
  refused(await world.post(`/v2/files/${VIDEO}/start-from/set`, { time: 30 }, half), 401, 'invalid_scope')
  assert.equal(await world.position(), 0)

  const verify = (token, code) => world.post('/v2/two_factor/verify/totp', { code }, token)
  refused(await verify(half, '000000'), 400, 'invalid_code')
  refused(await verify(half, ''), 400, 'invalid_code')
  refused(await verify(null, '123456'), 401, 'invalid_scope')
  assert.equal(await world.scope(half), 'two_factor')

  const whole = (await verify(half, '123456')).json.token
  assert.notEqual(whole, half)
  assert.equal(await world.scope(whole), 'default')
  assert.equal(await world.scope(half), null, 'the first token is used up')
  refused(await verify(half, '123456'), 401, 'invalid_scope')

  const codes = (await world.get('/v2/two_factor/recovery_codes')).json.recovery_codes.codes
  const second = (await login(world, 'robin', PASSWORD)).json.access_token
  assert.equal((await verify(second, codes[0].code)).status, 200)
  const third = (await login(world, 'robin', PASSWORD)).json.access_token
  refused(await verify(third, codes[0].code), 400, 'code_not_found')
  assert.equal(await world.scope(third), 'two_factor')
})

test('signing out ends that token and leaves the others', async (t) => {
  const world = await start(t)
  const sign = async () => (await login(world, 'robin', PASSWORD)).json.access_token
  const [one, two, three] = [await sign(), await sign(), await sign()]

  assert.equal((await world.post('/v2/oauth/grants/logout', undefined, one)).status, 200)
  refused(await world.get(LIST, one), 401, 'Unauthorized')
  assert.equal((await world.get(LIST, two)).status, 200)

  const clients = (await world.get('/v2/oauth/clients', two)).json.clients
  const own = clients.find((client) => client.active)
  assert.equal(clients.filter((client) => client.active).length, 1)
  assert.equal((await world.post(`/v2/oauth/clients/${own.id}/delete`)).status, 200)
  refused(await world.get(LIST, two), 401, 'Unauthorized')

  assert.equal((await world.post('/v2/oauth/clients/delete-all', undefined, three)).status, 200)
  assert.equal(await world.scope(three), 'default')
  assert.equal(await world.scope(world.token), null)
  const next = await sign()
  assert.ok(![one, two, three].includes(next), 'a new login repeats an old token')

  await world.reset()
  assert.equal(await world.scope(world.token), 'default')
  assert.equal(await world.scope(three), null)
})

test('expired download links stay refused until a reset', async (t) => {
  const world = await start(t)
  const downloadToken = async () =>
    (await world.get('/v2/account/info?download_token=1')).json.info.download_token
  const open = (token) => world.get(`/v2/files/${VIDEO}/stream`, token)
  const video = world.path(world.video)
  assert.equal((await world.get(video, null)).status, 200)

  const tokens = [await downloadToken()]
  for (let round = 0; round < 2; round += 1) {
    await world.control('POST', 'links/expire')
    tokens.push(await downloadToken())
  }
  assert.equal(new Set(tokens).size, 3)
  refused(await world.get(video, null), 401, 'Unauthorized')
  refused(await open(tokens[0]), 401, 'Unauthorized')
  refused(await open(tokens[1]), 401, 'Unauthorized')
  assert.equal((await open(tokens[2])).status, 302)
  assert.equal((await world.get(LIST)).status, 200, 'the account stays signed in')

  await world.reset()
  assert.equal((await world.get(video, null)).status, 200)
  refused(await open(tokens[2]), 401, 'Unauthorized')
})

test('links that expire while a content request is held are refused', async (t) => {
  const world = await start(t)
  await world.fault('media.content', 'hold', { times: 1 })
  const held = world.begin('GET', world.path(world.video))
  await world.waiting('media.content')
  await world.control('POST', 'links/expire')
  assert.equal(held.settled, false)
  await world.release('media.content')
  refused(await held.done, 401, 'Unauthorized')
  await waitFor('the log entry', async () =>
    (await world.log()).some((entry) => entry.operation === 'media.content' && entry.status === 401) || undefined)
})

test.todo('gap: nothing here limits repeated wrong passwords or codes; the emulator does not model abuse protection')
test.todo('gap: account tokens have no expiry in the emulator, so only revocation and reset are covered')
test.todo('gap: whether a password reset ends other sessions is unverified against put.io')
