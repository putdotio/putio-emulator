// PUTEMU=/absolute/path/to/putemu node --test capture/capture.test.mjs
//
// The guards, the copy and the file, against emulators on this machine only.

import assert from 'node:assert/strict'
import { chmodSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

import { AREAS, EPISODE, FILMS, SHOWS, VIDEO } from './areas.mjs'
import { captureText } from './file.mjs'
import { check as checkCopy, children, copyFolder, copyInto, idOf, nameFiles, remove, strangers, tree } from './fixture.mjs'
import { ALLOWED, CREATE_FOLDER, TUS, check, firstFolder, named } from './guard.mjs'
import { Putemu } from './putemu.mjs'
import { Questions } from './questions.mjs'
import { ACCOUNT, Answer, Side } from './side.mjs'

const program = process.env.PUTEMU ?? process.env.PUTILATOR
if (!program) throw new Error('set PUTEMU to the absolute path of the program')

async function start(t) {
  const putemu = await Putemu.start(program)
  t.after(() => putemu.stop())
  return putemu
}

const ruleOf = (method, shape) => ALLOWED.find((one) => one.method === method && one.shape === shape)

test('refuses every request that is not in the list', async () => {
  const base = 'http://127.0.0.1:7888'
  for (const [method, path] of [
    ['GET', '/v2/files/list?parent_id=1'], ['GET', '/v2/files/1/stream'], ['POST', '/v2/files/upload'],
    ['GET', '/v2/config'],
  ]) {
    assert.ok(check(base, method, base + path), path)
  }
  for (const [method, path] of [
    ['POST', '/v2/trash/empty'], ['POST', '/v2/events/delete'], ['POST', '/v2/account/settings'],
    ['POST', '/v2/oauth/clients/delete-all'], ['DELETE', '/v2/files/list'], ['POST', '/v2/files/1/stream'],
    ['GET', '/v2/files/1/stream/more'], ['GET', '/v2/files//stream'], ['GET', '/v2/files/./stream'],
    ['GET', '/v2/files/../stream'], ['GET', '/v2/files/%2e%2E/stream'], ['GET', '/v2/files/1%2Fmove/stream'],
    ['GET', '/v2/files/1%5cmove/stream'], ['GET', '/v2/files/1\\move/stream'],
  ]) {
    assert.throws(() => check(base, method, base + path), /not in the list/, `${method} ${path}`)
  }
  const side = new Side(base, 'made-up-token')
  await assert.rejects(side.post('/v2/trash/empty', ''), /not in the list/)
})

test('refuses every host but its own emulator', async () => {
  for (const origin of [
    'https://api.put.io', 'https://upload.put.io', 'http://api.put.io', 'https://put.io.example.com',
    'https://example.com', 'http://127.0.0.1:7889', 'http://127.0.0.1', 'https://127.0.0.1:7888',
    'http://localhost:7888', 'http://user@127.0.0.1:7888', 'http://127.0.0.1:7888@example.com',
    'http://127.0.0.1:7888.example.com',
  ]) {
    assert.throws(() => check('http://127.0.0.1:7888', 'GET', `${origin}/v2/config`), /not this putemu/, origin)
  }
  // Even a side that was made for another host sends nothing.
  await assert.rejects(new Side('https://api.put.io', 'made-up-token').get('/v2/config'), /only an emulator on this machine/)
})

test('finds every file that a request names', () => {
  const move = ruleOf('POST', '/v2/files/move').places
  const ids = (...request) => named(...request).map(({ id }) => id)
  assert.deepEqual(ids(move, '/move', '/move', '', 'file_ids=1,2&parent_id=3'), [1, 2, 3])
  assert.deepEqual(ids(move, '/move', '/move', 'parent_id=4', 'file_ids=1&parent_id=3'), [4, 1, 3])
  const inPath = ruleOf('POST', '/v2/files/{}/start-from/delete').places
  assert.deepEqual(ids(inPath, '/files/{}/delete', '/files/7/delete', '', 'time=1'), [7])
  for (const [query, form] of [
    ['', ''], ['', 'file_ids=1'], ['', 'parent_id=1'], ['', 'file_ids=&parent_id=1'],
    ['', 'file_ids=1%2C2&parent_id=1'], ['', 'file_ids=-1&parent_id=1'], ['', 'file_ids=1&parent_id=1&cursor=x'],
    ['cursor=x', 'file_ids=1&parent_id=1'], ['', 'file_ids=1&parent_id=1&file%5Fids=2'],
    ['', 'file_ids=99999999999999999999&parent_id=1'],
  ]) {
    assert.throws(() => named(move, '/move', '/move', query, form), /is not a file id|can name a file|the request has no/, `${query} ${form}`)
  }
  assert.throws(() => named(inPath, '/files/{}/delete', '/files/x/delete', '', ''), /is not a file id/)
})

test('changes only files below its own folder', async (t) => {
  const putemu = await start(t)
  const side = await Side.open(putemu)
  await nameFiles(side, 0)
  const [video, shows, episode, films] = [VIDEO, SHOWS, EPISODE, FILMS].map((name) => side.id(name))
  const change = (id) => side.post(`/v2/files/${id}/start-from/set`, 'time=1')
  side.root = shows
  assert.equal((await change(episode)).status, 200)
  const before = (await putemu.lines('log')).length

  const into = (id) => `name=x&parent_id=${id}`
  const remove = '/v2/files/delete'
  for (const [number, ask] of [
    () => change(video),
    () => side.get(`/v2/files/${video}/start-from/delete`),
    () => side.post(CREATE_FOLDER, into(0)),
    () => side.post(CREATE_FOLDER, into(films)),
    () => side.post(CREATE_FOLDER, 'name=x'),
    () => side.post(CREATE_FOLDER, firstFolder),
    () => side.post(remove, 'file_ids=0'),
    () => side.post(remove, `file_ids=${shows}`),
    () => side.post(remove, `file_ids=${episode},${video}`),
    () => side.post(remove, 'file_ids=99999'),
    () => side.post('/v2/files/set-sort-by', 'file_id=0&sort_by=NAME_ASC'),
    () => side.upload(0, 'x', Buffer.from('x')),
    () => side.send('POST', TUS, ACCOUNT, {}, { begin: { parent: 0, name: 'x', length: 1 } }),
    () => side.send('PATCH', `${TUS}1`, ACCOUNT, {}, { rest: { offset: 0, content: Buffer.from('x') } }),
    () => side.send('POST', remove, ACCOUNT, {}, { rest: { offset: 0, content: Buffer.from('x') } }),
  ].entries()) {
    await assert.rejects(ask, /was refused/, String(number))
  }
  for (const entry of (await putemu.lines('log')).slice(before)) assert.equal(entry.operation, 'files.list')

  side.root = undefined
  await assert.rejects(change(episode), /was refused/)
})

test('goes on only with an upload that began', async (t) => {
  let status = 200
  const server = http.createServer((request, response) => {
    response.writeHead(status, { location: `http://127.0.0.1:${server.address().port}${TUS}1` }).end()
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  t.after(() => server.close())
  const side = new Side(`http://127.0.0.1:${server.address().port}`, 'made-up-token')
  side.root = 1
  for (const [reply, goesOn] of [[200, false], [201, true]]) {
    status = reply
    await side.send('POST', TUS, ACCOUNT, {}, { begin: { parent: 1, name: 'x', length: 1 } })
    assert.equal(side.begun.has(`${side.base}${TUS}1`), goesOn, String(reply))
  }
})

test('asks again where a restored file is', async (t) => {
  const putemu = await start(t)
  const [side, other] = [await Side.open(putemu), await Side.open(putemu)]
  await nameFiles(side, 0)
  other.root = 0
  const [shows, films] = [side.id(SHOWS), side.id(FILMS)]
  side.root = shows
  const folder = async (name) => idOf((await side.post(CREATE_FOLDER, `name=${name}&parent_id=${shows}`)).json().file)
  const send = (path, id) => side.post(path, `file_ids=${id}`).then(({ status }) => status, () => 'refused')
  const [trash, forGood] = ['/v2/files/delete', '/v2/files/delete?skip_trash=true']
  const [restore, empty] = ['/v2/trash/restore', '/v2/trash/delete']

  const one = await folder('one')
  assert.equal(await send(restore, one), 'refused')
  assert.equal(await send(empty, one), 'refused')
  assert.equal(await send(trash, one), 200)
  assert.equal(await send(trash, one), 'refused')
  assert.equal(await send(restore, one), 200)
  assert.equal((await other.post('/v2/files/move', `file_ids=${one}&parent_id=${films}`)).status, 200)
  for (const path of [trash, forGood, restore, empty]) assert.equal(await send(path, one), 'refused', path)
  assert.equal((await side.get(`/v2/files/${one}`)).status, 200)

  const two = await folder('two')
  assert.equal(await send(forGood, two), 200)
  assert.equal(await send(trash, two), 200)
})

test('knows its own files by path and content', () => {
  const made = (...files) => files.map(([path, crc32]) => ({ path, crc32 }))
  const known = made(['Films', null], ['Films/a.mp4', '0a'])
  assert.equal(strangers(known, known), 0)
  for (const stranger of [
    ['Films/b.mp4', '0a'], ['Films/a.mp4', '0b'], ['Films/a.mp4', null], ['a.mp4', '0a'],
    ['Scratch/a.mp4', '0b'], ['Scratches', null],
  ]) {
    assert.equal(strangers(made(stranger), known), 1, String(stranger))
  }
  for (const scratch of [['Scratch', null], ['Scratch/new', null], ['Scratch/new/a.mp4', '0a']]) {
    assert.equal(strangers(made(scratch), known), 0, String(scratch))
  }
  assert.equal(strangers(made(['Films', null], ['Films', null]), known), 1)
})

test('stops before it changes a folder with other files', async (t) => {
  const putemu = await start(t)
  const side = await Side.open(putemu)
  const shows = idOf((await children(side, 0))[1])
  await assert.rejects(copyInto(side, side, shows), /holds 3 files/)
  for (const entry of await putemu.lines('log')) assert.equal(entry.method, 'GET')
})

test('leaves a file alone that appears after the check', async (t) => {
  const putemu = await start(t)
  const side = await Side.open(putemu)
  const fewer = await checkCopy(side, side, 0)
  const files = await tree(side, 0)
  const late = files.at(-1).file
  const shows = files.find(({ path }) => path === SHOWS).file
  assert.ok(fewer.delete(idOf(late)))
  for (const ask of [
    () => copyFolder(side, side, late.parent_id, late.parent_id, fewer),
    () => remove(side, late, fewer),
    () => remove(side, shows, fewer),
  ]) {
    await assert.rejects(ask, /new file appeared/)
  }
  for (const entry of await putemu.lines('log')) assert.equal(entry.method, 'GET')
})

test('no program gets a variable of the caller, and one that names another host is stopped', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-fake-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  const fake = (name, url) => {
    const path = join(folder, name)
    writeFileSync(path, `#!${process.execPath}
if (process.argv.at(-1) !== 'start') { console.log(JSON.stringify(Object.keys(process.env))); process.exit() }
console.log(JSON.stringify({ url: ${JSON.stringify(url)}, token: Object.keys(process.env).sort().join() }))
setInterval(() => {}, 1000)
`)
    chmodSync(path, 0o700)
    return path
  }
  process.env.PUTIO_TEST_TOKEN = 'made-up-live-token'
  t.after(() => { delete process.env.PUTIO_TEST_TOKEN })
  const putemu = await Putemu.start(fake('local', 'http://127.0.0.1:1'))
  t.after(() => putemu.stop())
  assert.equal(putemu.token, 'HOME,TMPDIR,XDG_CACHE_HOME')
  assert.deepEqual((await putemu.lines('log'))[0].sort(), ['HOME', 'TMPDIR', 'XDG_CACHE_HOME'])
  await assert.rejects(Putemu.start(fake('other', 'https://api.put.io')), /not this machine/)
  await assert.rejects(Putemu.start('putemu'), /must be absolute/)
})

function sample(more = {}) {
  const side = Object.assign(new Side('http://127.0.0.1:41999', 'secret-account'), {
    downloadToken: 'secret-account-download', username: 'video', root: 0, names: new Map([[7, 'Films']]), ...more,
  })
  const answer = (type, text, headers = {}) => new Answer(200, { 'content-type': type, ...headers }, Buffer.from(text))
  const ask = (answer, path = '/v2/config') => ({ question: 'config', method: 'GET', path, form: '', answer })
  return { side, answer, ask, write: (...asked) => captureText('live', side, asked) }
}

test('a file has no token, user name, port or other header, and keeps numbers as they are', () => {
  const { answer, ask, write } = sample()
  const text = write(
    ask(answer('application/json', '{"a": 1.0, "b": 1, "video": "video", "kind": "a video", "host": "127.0.0.1:41999"}', {
      'set-cookie': 'session=1', location: 'http://127.0.0.1:41999/stream/7?oauth_token=secret-account-download',
    }), 'http://127.0.0.1:41999/v2/config?oauth_token=secret-account'),
    ask(answer('text/html', 'secret page')),
    ask(answer('text/vtt', 'WEBVTT\n')),
    ask(answer('application/json', '')),
  )
  for (const secret of ['secret', '41999', 'session', 'cookie']) assert.ok(!text.includes(secret), secret)
  assert.ok(text.includes('{"json":{"a": 1.0, "b": 1, "video": "made-up-live-user", "kind": "a video", "host": "127.0.0.1:7888"}}'))
  const [first, page, lines, empty] = JSON.parse(text).questions
  assert.equal(first.headers.location, 'http://127.0.0.1:7888/stream/7?oauth_token=made-up-live-download')
  assert.equal(first.path, 'http://127.0.0.1:7888/v2/config?oauth_token=made-up-live-account')
  assert.deepEqual(Object.keys(page.body.bytes), ['length', 'crc32', 'first_byte'])
  assert.equal(lines.body.text, 'WEBVTT\n')
  assert.deepEqual(empty.body.bytes, { length: 0, crc32: 0, first_byte: null })
})

test('refuses a token that it cannot replace safely', () => {
  for (const more of [{ token: 'ab' }, { token: 'with space!' }, { downloadToken: 'secret-account' }]) {
    const { answer, ask, write } = sample(more)
    assert.throws(() => write(ask(answer('application/json', '{}'))), /cannot be replaced safely/)
  }
})

test('the values of an option come from putemu, and no capture is kept here', () => {
  const ask = new Questions({}, [{ name: 'files.set-sort-by', query: {}, form: { sort_by: { one_of: ['A', 'B'] } } }])
  assert.deepEqual(ask.values('files.set-sort-by', 'sort_by'), ['A', 'B'])
  assert.throws(() => ask.values('files.move', 'sort_by'), /no list of values/)
  assert.equal(AREAS.length, 10)
  assert.equal(new Set(ALLOWED.map(({ method, shape }) => `${method} ${shape}`)).size, ALLOWED.length)
  assert.deepEqual(readdirSync(new URL('.', import.meta.url)).filter((name) => name.endsWith('.json')), [])
})
