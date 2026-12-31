import assert from 'node:assert/strict'
import { test } from 'node:test'

import { bearer, refused, start, VIDEO, waitFor } from './harness.mjs'

const SHOWS = 102
const LOW_TIDE = 103
const EPISODE = 1003
const FILMS = 101
const GUEST_LIST = '/v2/public_share/files/list'

/** Every way in that a guest can have saved, as paths that need no header. */
async function saved(world, link, file) {
  const url = `/v2/public_share/files/${file}/url?oauth_token=${link.token}`
  const reply = await world.get(url, null)
  assert.equal(reply.status, 200)
  return [
    `/v2/public_share?id=${link.token}`,
    `${GUEST_LIST}?oauth_token=${link.token}`,
    url,
    world.path(reply.json.url),
  ]
}

async function statuses(world, paths) {
  const found = []
  for (const path of paths) found.push((await world.get(path, null)).status)
  return found
}

const all = (status) => [status, status, status, status]

test('a guest sees only what the link opens', async (t) => {
  const world = await start(t)
  const link = await world.share(SHOWS)
  const guest = (path) => world.get(path, link.token)

  const page = await guest('/v2/public_share')
  assert.equal(page.status, 200)
  assert.equal(page.json.public_share.user_file.id, SHOWS)
  const top = await guest(GUEST_LIST)
  assert.deepEqual(top.json.files.map((file) => file.id), [LOW_TIDE])
  assert.equal(top.json.parent.parent_id, null, 'the folder above stays unknown')
  const below = await guest(`${GUEST_LIST}?parent_id=${LOW_TIDE}&breadcrumbs=1`)
  assert.equal(below.status, 200)
  assert.deepEqual(below.json.breadcrumbs.map(([id]) => id), [SHOWS])
  const url = await guest(`/v2/public_share/files/${EPISODE}/url`)
  assert.equal(url.status, 200)
  assert.equal((await world.get(world.path(url.json.url), null)).status, 200)

  const downloadToken = new URL(world.video).searchParams.get('oauth_token')
  for (const reply of [page, top, below, url]) {
    for (const hidden of [world.token, downloadToken, world.secret]) {
      assert.ok(!reply.bytes.includes(hidden), 'a guest sees a token of the owner')
    }
  }

  for (const outside of [0, FILMS, VIDEO, 999999]) {
    refused(await guest(`${GUEST_LIST}?parent_id=${outside}`), 404, 'NotFound')
    for (const way of ['url', 'stream', 'mp4/stream']) {
      refused(await guest(`/v2/public_share/files/${outside}/${way}`), 404, 'NotFound')
    }
  }
  refused(await guest(`${GUEST_LIST}?parent_id=-1`), 404, 'NotFound')
})

test('a link to one file does not open its folder', async (t) => {
  const world = await start(t)
  const link = await world.share(VIDEO)
  const guest = (path) => world.get(path, link.token)
  assert.equal((await guest(`/v2/public_share/files/${VIDEO}/url`)).status, 200)
  for (const outside of [FILMS, 1002, EPISODE]) {
    refused(await guest(`/v2/public_share/files/${outside}/url`), 404, 'NotFound')
  }
  refused(await guest(`${GUEST_LIST}?parent_id=${FILMS}`), 404, 'NotFound')
})

test('a guest token cannot read or change the account', async (t) => {
  const world = await start(t)
  const link = await world.share(FILMS)
  const guest = bearer(link.token)
  for (const [method, path, body] of [
    ['GET', '/v2/account/info?download_token=1'],
    ['GET', '/v2/files/list'],
    ['GET', '/v2/public_share/list'],
    ['GET', '/v2/oauth/clients'],
    ['GET', `/v2/files/${VIDEO}/stream`],
    ['GET', `/v2/files/${VIDEO}/start-from`],
    ['POST', `/v2/files/${VIDEO}/start-from/set`, { time: 30 }],
    ['POST', '/v2/files/delete', { file_ids: String(VIDEO) }],
    ['POST', `/v2/public_share/${VIDEO}`],
    ['DELETE', `/v2/public_share/${link.id}`],
    ['POST', '/v2/oauth/clients/delete-all'],
  ]) {
    refused(await world.send(method, path, { headers: guest, body }), 401, 'invalid_scope')
  }
  assert.equal(await world.scope(link.token), null)
  // Only the page of a link takes its token as `id`.
  refused(await world.get(`/v2/public_share/list?id=${link.token}`, null), 401, 'Unauthorized')
  refused(await world.get(`${GUEST_LIST}?id=${link.token}`, null), 401, 'Unauthorized')

  assert.equal(await world.position(), 0)
  assert.deepEqual(await world.links(), [link])
  assert.ok((await world.get(`/v2/files/list?parent_id=${FILMS}`)).json.files.some((file) => file.id === VIDEO))
})

test('the owner is not a guest, and a link opens only its own world', async (t) => {
  const world = await start(t)
  const link = await world.share(VIDEO)
  for (const path of ['/v2/public_share', GUEST_LIST, `/v2/public_share/files/${VIDEO}/url`]) {
    refused(await world.get(path), 401, 'invalid_scope')
    refused(await world.get(path, null), 401, 'Unauthorized')
    refused(await world.get(path, 'nope'), 401, 'Unauthorized')
  }
  const other = await world.world()
  assert.notEqual((await other.share(VIDEO)).token, link.token)
  refused(await other.get('/v2/public_share', link.token), 401, 'Unauthorized')
})

test('a link ends after exactly 48 hours and stays listed', async (t) => {
  const world = await start(t)
  await world.at('2030-01-01T12:00:00Z')
  const link = await world.share(FILMS)
  assert.equal(link.expiration_date, '2030-01-03T12:00:00')
  const paths = await saved(world, link, VIDEO)

  await world.at('2030-01-03T11:59:59Z')
  assert.deepEqual(await statuses(world, paths), all(200))
  await world.at('2030-01-03T12:00:00Z')
  for (const path of paths) refused(await world.get(path, null), 401, 'Unauthorized')
  assert.deepEqual(await world.links(), [link])
  assert.equal((await world.revoke(link)).status, 200)
  assert.deepEqual(await world.links(), [])
})

test('revocation ends one link for good', async (t) => {
  const world = await start(t)
  const [one, two] = [await world.share(FILMS), await world.share(FILMS)]
  assert.notEqual(one.token, two.token)
  const [first, second] = [await saved(world, one, VIDEO), await saved(world, two, VIDEO)]

  assert.equal((await world.revoke(one)).status, 200)
  for (const path of first) refused(await world.get(path, null), 401, 'Unauthorized')
  assert.deepEqual(await statuses(world, second), all(200))
  refused(await world.revoke(one), 404, 'NotFound')
  assert.deepEqual(await world.links(), [two])

  // The newest link, so an id that counts what is left would repeat.
  assert.equal((await world.revoke(two)).status, 200)
  const three = await world.share(FILMS)
  assert.ok(![one.token, two.token].includes(three.token), 'a new link repeats a revoked token')
  assert.deepEqual(await statuses(world, [...first, ...second]), [...all(401), ...all(401)])
})

test('a link ends with its file and with a reset', async (t) => {
  const world = await start(t)
  const link = await world.share(VIDEO)
  const paths = await saved(world, link, VIDEO)
  assert.equal((await world.post('/v2/files/delete', { file_ids: String(VIDEO) })).status, 200)
  assert.deepEqual(await statuses(world, paths), all(401))
  assert.deepEqual(await world.links(), [])

  await world.reset()
  assert.deepEqual(await world.links(), [])
  assert.deepEqual(await statuses(world, paths), all(401), 'the file is back, the link is not')
})

test('a file that leaves the shared folder leaves the link too', async (t) => {
  const world = await start(t)
  const link = await world.share(FILMS)
  const [page, list, url, download] = await saved(world, link, VIDEO)
  const moved = await world.post('/v2/files/move', { file_ids: String(VIDEO), parent_id: SHOWS })
  assert.equal(moved.status, 200)
  for (const path of [url, download]) refused(await world.get(path, null), 404, 'NotFound')
  assert.deepEqual([(await world.get(page, null)).status, (await world.get(list, null)).status], [200, 200])
})

test('a guest request that was held loses access that ended meanwhile', async (t) => {
  const world = await start(t)
  const operation = 'sharing.public.files'
  for (const [why, end] of [
    ['revocation', (link) => world.revoke(link)],
    ['expiry', () => world.at('2030-01-03T12:00:00Z')],
  ]) {
    await world.reset()
    await world.at('2030-01-01T12:00:00Z')
    const link = await world.share(FILMS)
    await world.fault(operation, 'hold', { times: 1 })
    const held = world.begin('GET', GUEST_LIST, { headers: bearer(link.token) })
    await world.waiting(operation)
    await end(link)
    assert.equal(held.settled, false, why)
    assert.deepEqual(await world.release(operation), { released: 1 })
    refused(await held.done, 401, 'Unauthorized')
  }
})

test('a guest reply that was ready before revocation still arrives, once', async (t) => {
  const world = await start(t)
  const operation = 'sharing.public.files'
  const link = await world.share(FILMS)
  await world.fault(operation, 'hold_reply', { times: 1 })
  const held = world.begin('GET', GUEST_LIST, { headers: bearer(link.token) })
  await world.waiting(operation)
  assert.equal((await world.revoke(link)).status, 200)
  refused(await world.get(GUEST_LIST, link.token), 401, 'Unauthorized')
  assert.equal(held.settled, false)
  await world.release(operation)
  const reply = await held.done
  assert.equal(reply.status, 200)
  assert.ok(reply.json.files.some((file) => file.id === VIDEO))
})

test.todo('gap: guest answers are marked assumed, so these scopes and 401 replies are not compared with put.io')
test.todo('gap: 48 hours is a made-up time of the emulator, not a limit of put.io')

test('revocation blocks a new download while the started guest stream finishes', async (t) => {
  const world = await start(t)
  const link = await world.share(FILMS)
  const download = (await saved(world, link, VIDEO))[3]
  const expected = await world.get(download, null)
  assert.equal(expected.status, 200)
  await world.fault('sharing.public.stream', { bytes_per_second: 250000 }, { times: 1 })
  const stream = world.begin('GET', download)
  await waitFor('the first guest bytes', () => stream.received || undefined)
  assert.equal((await world.revoke(link)).status, 200)
  refused(await world.get(download, null), 401, 'Unauthorized')
  assert.ok(stream.received < expected.bytes.length)
  const reply = await stream.done
  assert.equal(reply.status, 200)
  assert.deepEqual(reply.bytes, expected.bytes)
})
