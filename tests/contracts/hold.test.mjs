import assert from 'node:assert/strict'
import { test } from 'node:test'

import { bearer, CREATE_LINK, refused, SET_POSITION, start, VIDEO, waitFor } from './harness.mjs'

/** Two writes with different owners. `state` reads through another operation, which no fault holds. */
const WRITES = [
  {
    operation: SET_POSITION,
    begin: (world) => world.beginPosition(30),
    state: (world) => world.position(),
    old: 0,
    changed: 30,
  },
  {
    operation: CREATE_LINK,
    begin: (world) => world.begin('POST', `/v2/public_share/${VIDEO}`, { headers: bearer(world.token) }),
    state: async (world) => (await world.links()).length,
    old: 0,
    changed: 1,
  },
]

const entries = async (world, operation) =>
  (await world.log()).filter((entry) => entry.operation === operation)

for (const { operation, begin, state, old, changed } of WRITES) {
  for (const effect of ['hold', 'hold_reply']) {
    const meanwhile = effect === 'hold' ? old : changed

    test(`${effect} of ${operation} ends with release, clear or reset`, async (t) => {
      const world = await start(t)
      for (const end of ['release', 'clear', 'reset']) {
        await world.reset()
        assert.equal(await state(world), old)
        await world.fault(operation, effect, { times: 1 })
        const held = begin(world)
        await world.waiting(operation)

        assert.equal(await state(world), meanwhile, `${end}: the state while it waits`)
        assert.equal(held.settled, false, `${end}: it has a reply too early`)
        const [fault] = await world.faults()
        assert.deepEqual([fault.acted, fault.waiting, fault.times], [1, 1, 0])
        assert.deepEqual(await entries(world, operation), [], 'a request without a reply is not in the log')

        if (end === 'reset') {
          await world.reset()
          refused(await held.done, 503, 'PUTEMU_RESET')
          assert.deepEqual(await world.faults(), [])
          assert.deepEqual(await world.release(operation), { released: 0 })
          assert.equal(await state(world), old, 'the old write is in the new world')
          assert.deepEqual(await entries(world, operation), [], 'the old request is in the new log')
        } else {
          assert.deepEqual(await world.release('files.next'), { released: 0 })
          assert.equal(held.settled, false, 'the release of another operation let it go')
          if (end === 'release') assert.deepEqual(await world.release(operation), { released: 1 })
          else assert.deepEqual(await world.control('POST', 'fault/clear'), { done: true })
          assert.equal((await held.done).status, 200)
          assert.equal(await state(world), changed)
          const [entry, ...more] = await entries(world, operation)
          assert.deepEqual([entry.status, entry.fault, more.length], [200, effect, 0])
        }

        // The fault is used up, so the next write goes through at once.
        assert.equal((await begin(world).done).status, 200)
      }
    })

    test(`a client that leaves during ${effect} of ${operation}`, async (t) => {
      const world = await start(t)
      await world.fault(operation, effect, { times: 1 })
      const held = begin(world)
      await world.waiting(operation)
      held.leave()
      await assert.rejects(held.done)
      const entry = await waitFor('the log entry', async () => (await entries(world, operation))[0])
      assert.equal(entry.status, null)
      assert.equal(entry.fault, effect)
      assert.equal(await state(world), meanwhile)
      assert.deepEqual(await world.release(operation), { released: 0 })
      assert.equal(await state(world), meanwhile, 'the release brought the write back')
    })
  }
}

test('a release lets every held write go and keeps an endless hold', async (t) => {
  const world = await start(t)
  await world.fault(SET_POSITION, 'hold')
  const held = [world.beginPosition(30), world.beginPosition(30), world.beginPosition(30)]
  await world.waiting(SET_POSITION, 3)
  assert.equal(await world.position(), 0)
  assert.deepEqual(await world.release(SET_POSITION), { released: 3 })
  for (const one of held) assert.equal((await one.done).status, 200)
  assert.equal(await world.position(), 30)

  const next = world.beginPosition(45)
  await world.waiting(SET_POSITION)
  assert.equal(await world.position(), 30)
  await world.release(SET_POSITION)
  assert.equal((await next.done).status, 200)
  assert.equal(await world.position(), 45)
})

test('a held write loses to a token that was signed out meanwhile', async (t) => {
  const world = await start(t, ['--approve-codes'])
  const code = (await world.get('/v2/oauth2/oob/code?app_id=7', null)).json.code
  const token = (await world.get(`/v2/oauth2/oob/code/${code}`, null)).json.oauth_token
  await world.fault(SET_POSITION, 'hold', { times: 1 })
  const held = world.begin('POST', `/v2/files/${VIDEO}/start-from/set`, {
    headers: bearer(token), body: { time: 30 },
  })
  await world.waiting(SET_POSITION)
  assert.equal((await world.post('/v2/oauth/grants/logout', undefined, token)).status, 200)
  await world.release(SET_POSITION)
  refused(await held.done, 401, 'Unauthorized')
  assert.equal(await world.position(), 0)
})

test('a held reply keeps its old content while newer writes land', async (t) => {
  const world = await start(t)
  await world.fault('files.start-from', 'hold_reply', { times: 1 })
  const old = world.begin('GET', `/v2/files/${VIDEO}/start-from`, { headers: bearer(world.token) })
  await world.waiting('files.start-from')
  assert.equal((await world.beginPosition(30).done).status, 200)
  assert.equal(await world.position(), 30)
  assert.equal(old.settled, false)
  await world.release('files.start-from')
  assert.equal((await old.done).json.start_from, 0)
})

test('a reset of one world leaves a held write in another', async (t) => {
  const first = await start(t)
  const second = await first.world()
  for (const world of [first, second]) await world.fault(SET_POSITION, 'hold', { times: 1 })
  const [one, two] = [first.beginPosition(30), second.beginPosition(30)]
  await first.waiting(SET_POSITION)
  await second.waiting(SET_POSITION)
  await first.reset()
  refused(await one.done, 503, 'PUTEMU_RESET')
  assert.equal(two.settled, false)
  await second.waiting(SET_POSITION)
  assert.deepEqual(await second.release(SET_POSITION), { released: 1 })
  assert.equal((await two.done).status, 200)
  assert.deepEqual([await first.position(), await second.position()], [0, 30])
})

test('a write whose body was on its way changes nothing after a reset', async (t) => {
  const world = await start(t)
  const late = world.begin('POST', `/v2/files/${VIDEO}/start-from/set`, {
    headers: bearer(world.token), late: 11,
  })
  await late.ready
  await world.reset()
  refused(await late.done, 503, 'PUTEMU_RESET')
  assert.equal(await world.position(), 0)
  assert.deepEqual(await entries(world, SET_POSITION), [])
})

test('a control that began before a reset does not touch the new world', async (t) => {
  const world = await start(t)
  const operation = SET_POSITION
  for (const [name, body] of [
    ['fault/release', { operation }],
    ['fault/clear', {}],
    ['reset', {}],
  ]) {
    await world.reset()
    const text = JSON.stringify(body)
    const late = world.begin('POST', `/_putemu/${name}`, {
      headers: bearer(world.secret), late: Buffer.byteLength(text),
    })
    await late.ready
    await world.reset()
    await world.fault(operation, 'hold', { times: 1 })
    const held = world.beginPosition(30)
    await world.waiting(operation)

    late.finish(text)
    const reply = await late.done
    assert.equal(reply.status, 400, name)
    assert.equal(typeof reply.json.error, 'string')
    await world.waiting(operation)
    assert.equal(held.settled, false, name)
    assert.equal(await world.position(), 0, name)
    assert.deepEqual(await world.release(operation), { released: 1 })
    assert.equal((await held.done).status, 200)
    assert.equal(await world.position(), 30)
  }
})

for (const operation of ['files.upload', 'uploads.append', 'updates.open']) {
  test(`reset cancels a held ${operation} before it reaches the next world`, async (t) => {
    const world = await start(t)
    const auth = bearer(world.token)
    const tus = { ...auth, 'tus-resumable': '1.0.0' }
    const files = async () => (await world.get('/v2/files/list?parent_id=101')).json.files.map(f => f.id)
    const before = await files()
    await world.fault(operation, 'hold', { times: 1 })
    let held
    let path
    if (operation === 'files.upload') {
      const field = '--x\r\ncontent-disposition: form-data; name='
      held = world.begin('POST', '/v2/files/upload', {
        headers: { ...auth, 'content-type': 'multipart/form-data; boundary=x' },
        body: `${field}"file"; filename="blob"\r\n\r\nabc\r\n${field}"filename"\r\n\r\nTide.bin\r\n${field}"parent_id"\r\n\r\n101\r\n--x--\r\n`,
      })
    } else if (operation === 'uploads.append') {
      const created = await world.send('POST', '/files/', {
        headers: { ...tus, 'upload-length': 3, 'upload-metadata': 'name VGlkZS5iaW4=,parent_id MTAx' },
      })
      assert.equal(created.status, 201)
      path = world.path(created.headers.location)
      held = world.begin('PATCH', path, {
        headers: { ...tus, 'upload-offset': 0, 'content-type': 'application/offset+octet-stream' },
        body: 'abc',
      })
    } else {
      held = world.begin('POST', '/socket/sockjs/000/tide/xhr_streaming')
    }
    await world.waiting(operation)
    assert.equal(held.settled, false)
    await world.reset()
    refused(await held.done, 503, 'PUTEMU_RESET')
    assert.deepEqual(await world.release(operation), { released: 0 })
    assert.deepEqual(await entries(world, operation), [])
    assert.deepEqual(await files(), before)
    if (path) assert.equal((await world.send('HEAD', path, { headers: tus })).status, 404)
    if (operation === 'updates.open') {
      const fresh = world.begin('POST', '/socket/sockjs/000/tide/xhr_streaming')
      await waitFor('a fresh SockJS opening', () => fresh.received >= 2051 || undefined)
      fresh.leave()
      await assert.rejects(fresh.done)
    }
  })
}
test.todo('gap: a reset at the very moment of a release is not forced; the order of the two is up to the scheduler')
