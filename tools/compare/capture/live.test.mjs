// PUTEMU=/absolute/path/to/putemu [COMPARE=/absolute/path/to/compare] node --test capture/live.test.mjs
//
// live.mjs against a made-up put.io. It is an emulator on this machine behind a function that takes the
// place of TLS: no test here can open a connection to another host, and every token is made up.

import assert from 'node:assert/strict'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

import { FOLDER, check, split } from './guard.mjs'
import { LIVE_TOKEN, SWITCH, run } from './live.mjs'
import { Putemu } from './putemu.mjs'
import { PUT_IO, putIoWire } from './putio.mjs'
import { DOWNLOAD, NO_TOKEN, Side } from './side.mjs'
import { LOCAL_WIRE } from './wire.mjs'

const program = process.env.PUTEMU ?? process.env.PUTILATOR
if (!program) throw new Error('set PUTEMU to the absolute path of the program')
/** With it, one test also runs the real comparison. */
const realCompare = process.env.COMPARE

const TOKEN = 'made-up-secret-account'
const DOWNLOAD_TOKEN = 'made-up-secret-download'
const USER = 'secret-person'
const SECRETS = [TOKEN, DOWNLOAD_TOKEN, USER, 'robin@example.com', '111222333444']

/** Looks like put.io from outside: its hosts, its token and its user name. */
class FakePutIo {
  static async start(t) {
    const fake = new FakePutIo()
    fake.putemu = await Putemu.start(program)
    t.after(() => fake.putemu.stop())
    fake.downloadToken = (await fake.direct('GET', '/v2/account/info?download_token=1')).info.download_token
    fake.asked = []
    fake.send = (options, bytes) => fake.answer(options, bytes)
    return fake
  }

  /** A change by someone else, that the comparison does not see. */
  async direct(method, path, form = '') {
    const bytes = Buffer.from(form)
    const url = `${this.putemu.base}${path}${path.includes('?') ? '&' : '?'}oauth_token=${this.putemu.token}`
    const reply = await LOCAL_WIRE.request(method, url, {
      'content-type': 'application/x-www-form-urlencoded', 'content-length': bytes.length,
    }, bytes)
    assert.equal(reply.status, 200, path)
    return JSON.parse(reply.bytes.toString())
  }

  async create(name, parent) {
    return (await this.direct('POST', '/v2/files/create-folder', `name=${name}&parent_id=${parent}`)).file.id
  }

  /** What the comparison sent, as short lines. */
  lines() { return this.asked.map(({ method, path }) => `${method} ${path.split('?')[0]}`) }

  async answer(options, bytes) {
    const { protocol, host, servername, port, rejectUnauthorized, method, path, headers } = options
    this.asked.push({ host, method, path, headers, form: bytes.toString('latin1') })
    assert.equal(protocol, 'https:')
    assert.equal(port, 443)
    assert.equal(servername, host)
    assert.equal(rejectUnauthorized, true)
    assert.match(host, /^(api|upload|s1)\.put\.io$/)
    // Only these two may see the token of the account.
    if (host === 's1.put.io') assert.ok(!path.includes(TOKEN) && !JSON.stringify(headers).includes(TOKEN))
    await this.before?.(method, path, bytes.toString('latin1'))
    const inside = (text) => text.replaceAll(TOKEN, this.putemu.token).replaceAll(DOWNLOAD_TOKEN, this.downloadToken)
    const local = Object.fromEntries(Object.entries(headers).map(([name, value]) => [name, inside(String(value))]))
    const reply = await LOCAL_WIRE.request(method, this.putemu.base + inside(path), local, bytes)
    const outside = (text) => text
      .replaceAll(new RegExp(`${this.putemu.base.replaceAll('.', '\\.')}(/[a-z0-9]*)`, 'g'), (_, start) => {
        const name = { '/files': 'upload', '/stream': 's1', '/download': 's1', '/hls': 's1' }[start] ?? 'api'
        return `https://${name}.put.io${start}`
      })
      .replaceAll(this.downloadToken, DOWNLOAD_TOKEN).replaceAll(this.putemu.token, TOKEN)
      .replaceAll('"robin"', `"${USER}"`)
    const isText = /json|mpegurl|vtt|xspf/.test(reply.headers['content-type'] ?? '')
    const answer = {
      status: reply.status,
      headers: Object.fromEntries(Object.entries(reply.headers).map(([name, value]) => [name, outside(value)])),
      bytes: isText ? Buffer.from(outside(reply.bytes.toString())) : reply.bytes,
    }
    return await this.after?.(method, path, answer) ?? answer
  }
}

/** A comparison program that says what it got, without a value of it. */
function fakeCompare(folder, end = '') {
  const path = join(folder, 'compare')
  writeFileSync(path, `#!${process.execPath}
let text = ''
process.stdin.setEncoding('utf8').on('data', (more) => { text += more }).on('end', () => {
  const [live, putemu] = JSON.parse(text)
  if (live.origin === 'put.io') { ${end} }
  console.log(JSON.stringify({
    args: process.argv.slice(2), env: Object.keys(process.env), live: live.origin, putemu: putemu.origin,
    questions: [live.questions.length, putemu.questions.length], log: putemu.log.length,
    secrets: ${JSON.stringify([TOKEN, DOWNLOAD_TOKEN, USER])}.filter((secret) => text.includes(secret)),
    sort: putemu.questions.find((one) => one.question === 'create a folder')?.body.json.file.sort_by,
  }))
  if (live.origin === 'synthetic') console.log('This proves nothing about put.io itself')
})
`)
  chmodSync(path, 0o700)
  return path
}

/** Runs live.mjs as an operator would, and checks what every run must keep. */
async function operate(t, { send, args, env = {}, execArgv = [], end, compare } = {}) {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-live-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  const work = join(folder, 'work')
  mkdirSync(work)
  const output = []
  const all = { [LIVE_TOKEN]: TOKEN, ...env }
  const before = process.env.TMPDIR
  process.env.TMPDIR = work
  let code
  try {
    code = await run({
      args: args ?? [SWITCH, program, compare ?? fakeCompare(folder, end)], env: all, execArgv,
      send: send ?? (() => assert.fail('put.io got a request')),
      say: (text) => output.push(text), complain: (text) => output.push(text),
    })
  } finally {
    if (before === undefined) delete process.env.TMPDIR
    else process.env.TMPDIR = before
  }
  const text = output.join('\n')
  for (const secret of SECRETS) assert.ok(!text.includes(secret), 'the output has a live value')
  assert.equal(all[LIVE_TOKEN], undefined, 'the token stays in the environment')
  assert.deepEqual(readdirSync(work), [], 'a file is left')
  return { code, text }
}

test('it is off: put.io gets nothing without the switch, a token and a clean start', async (t) => {
  for (const [options, why] of [
    [{ args: [] }, /^Usage/],
    [{ args: [program, program] }, /^Usage/],
    [{ args: [program, program, SWITCH] }, /^Usage/],
    [{ args: [SWITCH, program] }, /^Usage/],
    [{ args: [SWITCH, 'putemu', program] }, /must be absolute/],
    [{ args: [SWITCH, program, '/missing'] }, /is not a program/],
    [{ env: { [LIVE_TOKEN]: undefined } }, /set PUTIO_TEST_TOKEN/],
    [{ env: { [LIVE_TOKEN]: '' } }, /is not a token/],
    [{ env: { [LIVE_TOKEN]: 'made up\r\nx: y' } }, /is not a token/],
    [{ env: { CI: 'true' } }, /does not run in CI/],
    [{ env: { NODE_DEBUG: 'http' } }, /unset NODE_DEBUG/],
    [{ env: { NODE_OPTIONS: '--tls-keylog=x' } }, /unset NODE_OPTIONS/],
    [{ env: { NODE_TLS_REJECT_UNAUTHORIZED: '0' } }, /unset NODE_TLS_REJECT_UNAUTHORIZED/],
    [{ env: { NODE_EXTRA_CA_CERTS: '/x' } }, /unset NODE_EXTRA_CA_CERTS/],
    [{ env: { NODE_USE_ENV_PROXY: '1' } }, /unset NODE_USE_ENV_PROXY/],
    [{ execArgv: ['--inspect'] }, /without options/],
  ]) {
    const { code, text } = await operate(t, options)
    assert.equal(code, 2, String(why))
    assert.match(text, why)
  }
})

test('an old or broken comparison program stops it before the first request', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'putemu-old-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  for (const [name, code] of [
    ['old', "console.error('Usage'); process.exit(2)"], ['quiet', ''], ['crash', 'process.abort()'],
    ['differs', "console.log('This proves nothing about put.io itself'); process.exit(1)"],
  ]) {
    const path = join(folder, name)
    writeFileSync(path, `#!${process.execPath}\n${code}\n`)
    chmodSync(path, 0o700)
    const result = await operate(t, { compare: path })
    assert.equal(result.code, 2, name)
    assert.match(result.text, /^live: the comparison program/)
  }
})

test('compares through a pipe, takes over the sort order and changes only its own folder', async (t) => {
  const fake = await FakePutIo.start(t)
  await fake.direct('POST', '/v2/account/settings', 'sort_by=SIZE_DESC')
  const outside = async () => (await fake.direct('GET', '/v2/files/list?parent_id=0&per_page=1000')).files
    .filter(({ name }) => name !== FOLDER)
    .map(({ id, name, size, updated_at: at }) => ({ id, name, size, at }))
  const before = await outside()
  assert.ok(before.length > 0)
  const { code, text } = await operate(t, { send: fake.send })
  assert.equal(code, 0, text)
  const { questions, log, sort, ...got } = JSON.parse(text)
  assert.deepEqual(got, { args: ['-'], env: [], live: 'put.io', putemu: 'synthetic', secrets: [] })
  assert.equal(sort, 'SIZE_DESC')
  assert.equal(questions[0], questions[1])
  assert.ok(questions[0] >= 572 && log >= questions[1])

  assert.deepEqual(await outside(), before)
  const settings = fake.asked.filter(({ path }) => path.startsWith('/v2/account/settings'))
  assert.ok(settings.length > 0 && settings.every(({ method }) => method === 'GET'))
  assert.deepEqual([...new Set(fake.asked.map(({ host }) => host))].sort(), ['api.put.io', 's1.put.io', 'upload.put.io'])
  for (const { method, path, host } of fake.asked) {
    assert.ok(check(PUT_IO, method, `https://${host}${path}`, putIoWire()), path)
  }
  if (!realCompare) return
  // The second run finds the folder of the first one.
  const real = await operate(t, { send: fake.send, compare: realCompare })
  assert.equal(real.code, 0, real.text)
  assert.match(real.text, /0 new differences, 0 unproven\nLive side put\.io, putemu side synthetic/)
})

test('the exit code and the words of the comparison come through, and nothing else', async (t) => {
  // These replies are enough to reach the comparison only at the end, so one emulator serves both.
  const fake = await FakePutIo.start(t)
  const differs = await operate(t, { send: fake.send, end: "console.log('NEW    x'); process.exit(1)" })
  assert.equal(differs.code, 1)
  assert.equal(differs.text, 'NEW    x')
  const crashed = await operate(t, { send: fake.send, end: 'console.error(text); process.exit(3)' })
  assert.equal(crashed.code, 2)
  assert.equal(crashed.text, 'live: the comparison program did not finish')
})

test('a folder with a file of someone else stops it before any change', async (t) => {
  const fake = await FakePutIo.start(t)
  const folder = await fake.create(FOLDER, 0)
  await fake.create('Holiday', folder)
  const { code, text } = await operate(t, { send: fake.send })
  assert.equal(code, 2)
  assert.match(text, /holds 1 files that this command did not make\. Nothing was changed/)
  for (const { method } of fake.asked) assert.equal(method, 'GET')
})

test('a file that appears after the check is left alone', async (t) => {
  const fake = await FakePutIo.start(t)
  const folder = await fake.create(FOLDER, 0)
  let lists = 0
  let late
  fake.before = async (method, path) => {
    // The first list is the check. The copy lists the folder again before it changes anything.
    if (path.startsWith(`/v2/files/list?parent_id=${folder}&`) && ++lists === 2) late = await fake.create('Late', folder)
  }
  const { code, text } = await operate(t, { send: fake.send })
  assert.equal(code, 2)
  assert.match(text, /a new file appeared/)
  assert.equal((await fake.direct('GET', `/v2/files/${late}`)).file.name, 'Late')
  for (const { method } of fake.asked) assert.equal(method, 'GET')
})

test('a file that someone moves out of the folder is not changed any more', async (t) => {
  const fake = await FakePutIo.start(t)
  // The root folder has another Films, so a move to there would do nothing.
  const elsewhere = await fake.create('Elsewhere', 0)
  let taken
  fake.after = async (method, path, answer) => {
    if (taken === undefined && method === 'POST' && path.startsWith('/v2/files/create-folder')) {
      const { file } = JSON.parse(answer.bytes)
      if (file.name === 'Films') {
        taken = file.id
        await fake.direct('POST', '/v2/files/move', `file_ids=${taken}&parent_id=${elsewhere}`)
        assert.equal((await fake.direct('GET', `/v2/files/${taken}`)).file.parent_id, elsewhere)
      }
    }
  }
  const { code, text } = await operate(t, { send: fake.send })
  assert.equal(code, 2)
  assert.match(text, /was refused: it names a file that is not below putemu-fixture/)
  const after = fake.asked.slice(fake.lines().lastIndexOf('POST /v2/files/create-folder') + 1)
  assert.ok(after.length > 0 && after.every(({ method }) => method === 'GET'))
})

test('no redirect leads to another host, and a storage host gets no token', async (t) => {
  for (const [link, why] of [
    ['https://example.com/stream/1?x=1', /a host that is not put\.io/],
    ['https://put.io.example.com/stream/1', /a host that is not put\.io/],
    ['https://notput.io/stream/1', /a host that is not put\.io/],
    ['http://s1.put.io/stream/1', /a host that is not put\.io/],
    ['https://s1.put.io:8443/stream/1', /a host that is not put\.io/],
    ['https://user@s1.put.io/stream/1', /a host that is not put\.io/],
    ['https://127.0.0.1/stream/1', /a host that is not put\.io/],
    ['https://api.put.io/v2/files/secret-person/zip', /GET \/v2\/files\/\*\/\* is not in the list/],
  ]) {
    const fake = await FakePutIo.start(t)
    const wire = putIoWire(async (options, bytes) => {
      const answer = await fake.send(options, bytes)
      return options.path.includes('/stream?') ? { ...answer, headers: { ...answer.headers, location: link } } : answer
    })
    const side = await Side.open({ base: PUT_IO, token: TOKEN }, wire)
    const answer = await side.send('GET', '/v2/files/1001/stream', DOWNLOAD)
    const { length } = fake.asked
    await assert.rejects(side.send('GET', answer.location(), NO_TOKEN), why, link)
    await assert.rejects(side.send('GET', 'https://s1.put.io/stream/1'), /does not get a token/)
    await assert.rejects(side.send('GET', 'https://s1.put.io/stream/1', DOWNLOAD), /does not get a token/)
    assert.equal(fake.asked.length, length, 'a refused request was sent')
  }
})

test('refuses requests that are not in the list, on put.io too', () => {
  const wire = putIoWire()
  for (const [method, url] of [
    ['GET', 'https://api.put.io/v2/files/list?parent_id=1'], ['GET', 'https://api.put.io/v2/files/1/stream'],
    ['POST', 'https://upload.put.io/v2/files/upload'], ['GET', 'https://s1.eu.put.io/stream/1'],
  ]) {
    assert.ok(check(PUT_IO, method, url, wire), url)
  }
  for (const [method, url] of [
    ['POST', 'https://api.put.io/v2/trash/empty'], ['POST', 'https://api.put.io/v2/events/delete'],
    ['POST', 'https://api.put.io/v2/account/settings'], ['POST', 'https://api.put.io/v2/oauth/clients/delete-all'],
    ['DELETE', 'https://api.put.io/v2/files/list'], ['POST', 'https://api.put.io/v2/files/1/stream'],
    ['GET', 'https://api.put.io/v2/files/1/stream/more'], ['GET', 'https://api.put.io/v2/files//stream'],
    ['GET', 'https://api.put.io/v2/files/./stream'], ['GET', 'https://api.put.io/v2/files/../stream'],
    ['GET', 'https://api.put.io/v2/files/%2e%2E/stream'], ['GET', 'https://api.put.io/v2/files/1%2Fmove/stream'],
    ['GET', 'https://api.put.io/v2/files/1%5cmove/stream'], ['GET', 'http://api.put.io/v2/files/list'],
    ['GET', 'https://put.io.example.com/v2/files/list'], ['GET', 'https://example.com/v2/files/list'],
    ['GET', 'http://127.0.0.1:7888/v2/config'],
  ]) {
    assert.throws(() => check(PUT_IO, method, url, wire), /not put\.io|not in the list/, `${method} ${url}`)
  }
  // The wire of put.io is no way around the rule for an emulator.
  assert.throws(() => check('http://127.0.0.1:7888', 'GET', 'https://api.put.io/v2/config', wire))
})

test('an account with an unknown sort order is not compared', async (t) => {
  const fake = await FakePutIo.start(t)
  fake.after = (method, path, answer) => (path.startsWith('/v2/account/settings')
    ? { ...answer, bytes: Buffer.from(`{"settings":{"sort_by":"${USER}&theme=x"}}`) } : undefined)
  const { code, text } = await operate(t, { send: fake.send })
  assert.equal(code, 2)
  assert.equal(text, 'live: the account has a sort order that putemu does not know')
})

test('an error shows no live value', async (t) => {
  for (const [spoil, why] of [
    [() => ({ status: 200, headers: {}, bytes: Buffer.from(`<${USER}> ${TOKEN}`) }), /a reply is not JSON/],
    [() => ({ status: 401, headers: {}, bytes: Buffer.from(USER) }), /status 401/],
    [() => ({ status: 200, headers: {}, bytes: Buffer.from('{"info":{}}') }), /no download_token/],
    [() => { throw new TypeError(`cannot read ${TOKEN}`) }, /not shown/],
    [() => { throw Object.assign(new Error(`connect ${USER}`), { code: 'ECONNREFUSED' }) }, /not shown/],
  ]) {
    const fake = await FakePutIo.start(t)
    fake.after = spoil
    const { code, text } = await operate(t, { send: fake.send })
    assert.equal(code, 2)
    assert.match(text, why)
    assert.equal(fake.asked.length, 1)
  }
})

test('only live.mjs can reach put.io, and it writes no file', () => {
  const read = (path) => readFileSync(path, 'utf8')
  const here = dirname(fileURLToPath(import.meta.url))
  const loaded = (path, seen = new Set()) => {
    if (seen.has(path)) return seen
    seen.add(path)
    for (const [, name] of read(path).matchAll(/from '(\.[^']+)'/g)) loaded(resolve(dirname(path), name), seen)
    return seen
  }
  const local = [...loaded(join(here, 'main.mjs'))]
  assert.ok(local.length > 5)
  for (const path of local) {
    assert.doesNotMatch(path, /(live|putio)\.mjs$/)
    assert.doesNotMatch(read(path), /from 'node:(https|http2|tls|net|dgram)'|\bfetch\(|import\(|PUTIO_TEST_TOKEN/, path)
  }
  for (const path of loaded(join(here, 'live.mjs'))) {
    assert.doesNotMatch(read(path), /writeFile|appendFile|createWriteStream|import\(/, path)
  }
  // No other file here starts it.
  for (const name of readdirSync(here).filter((one) => one.endsWith('.mjs') && !/^(live|live\.test)\.mjs$/.test(one))) {
    assert.doesNotMatch(read(join(here, name)), /from '\.\/live\.mjs'/, name)
  }
  assert.equal(split(`${PUT_IO}/v2/config`).origin, PUT_IO)
})
