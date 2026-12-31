// PUTEMU=/absolute/path/to/putemu COMPARE=/absolute/path/to/compare node --test capture/compare.test.mjs
//
// COMPARE is `blood build compare.main --release -o ...`. The whole way: ask two emulators, write
// both files, compare them, and see that every kind of break is found.

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test, { after, before } from 'node:test'

import { capture } from './main.mjs'

const program = process.env.PUTEMU ?? process.env.PUTILATOR
const compare = process.env.COMPARE
if (!program || !compare) throw new Error('set PUTEMU and COMPARE to the absolute paths of the two programs')

let folder
let good
before(async () => {
  folder = mkdtempSync(join(tmpdir(), 'putemu-compare-'))
  good = await capture(program)
})
after(() => rmSync(folder, { recursive: true, force: true }))

/** Changes one file or both, and gives the exit code and the lines that are not clean. */
function run(change = () => {}) {
  // `1.0` must stay `1.0`, so a number is written back as it was.
  const read = (text) => JSON.parse(text, (_, value, { source }) => (typeof value === 'number' ? JSON.rawJSON(source) : value))
  const files = { live: read(good.live), putemu: read(good.putemu) }
  change(files)
  for (const [name, file] of Object.entries(files)) writeFileSync(join(folder, `${name}.json`), JSON.stringify(file))
  const { status, stdout, stderr } = spawnSync(compare, [join(folder, 'live.json'), join(folder, 'putemu.json')], {
    encoding: 'utf8', env: {}, maxBuffer: 32 * 1024 * 1024,
  })
  assert.equal(stderr, '')
  const lines = stdout.split('\n')
  return { status, stdout, news: lines.filter((line) => line.startsWith('NEW')), known: lines.filter((line) => line.startsWith('known')) }
}

const find = (file, question) => {
  const found = file.questions.find((one) => one.question === question)
  assert.ok(found, question)
  return found
}
const bodyOf = (file, question) => find(file, question).body.json
/** Turns the answers that `pick` finds into errors on both sides, so they prove nothing. */
const failAll = (pick) => (files) => {
  let count = 0
  for (const file of Object.values(files)) {
    for (const question of file.questions.filter(pick)) {
      question.status = 500
      count += 1
    }
  }
  assert.ok(count > 0)
}
const isPath = (path) => (one) => one.path.split('?')[0] === path

test('two emulators do not differ and prove every live operation', () => {
  const { status, stdout, news } = run()
  assert.deepEqual(news, [])
  assert.equal(status, 0, stdout)
  assert.ok(good.count >= 572)
  assert.match(stdout, new RegExp(`${good.count} questions, 0 known and 0 new differences, 0 unproven`))
})

test('every known difference is still a question', () => {
  const tables = readFileSync(new URL('../tables.blood', import.meta.url), 'utf8')
  const known = [...tables.matchAll(/known\("([^"]+)", \[/g)].map(([, question]) => question)
  assert.ok(known.length >= 38)
  const { questions } = JSON.parse(good.putemu)
  for (const question of known) assert.ok(questions.some((one) => one.question === question), question)
})

test('finds a wrong answer', () => {
  const firstFile = (file) => bodyOf(file, 'list a folder').files[0]
  for (const [change, line] of [
    [({ putemu }) => { firstFile(putemu).file_type = 'FILE' }, /\(list a folder\): body files 0 file_type has another value/],
    [({ putemu }) => { delete firstFile(putemu).crc32 }, /\(list a folder\): body files 0 crc32 is missing in putemu/],
    [({ putemu }) => { find(putemu, 'list a video + stream_url_parent=1').body = find(putemu, 'list a video').body },
      /body parent stream_url is missing in putemu/],
    [({ putemu }) => { bodyOf(putemu, 'list a folder').files.reverse() }, /\(list a folder\): body files 0 /],
    [({ putemu }) => { putemu.questions[0].question = 'another question' }, /question is not the same on both sides/],
    [({ putemu }) => { putemu.questions.pop() }, /number is not the same on both sides/],
    [({ putemu }) => { putemu.log[0].unknown = true }, /has a part that putemu does not know/],
  ]) {
    const { status, news } = run(change)
    assert.equal(status, 1, String(line))
    assert.ok(news.some((one) => line.test(one)), `${line}\n${news.join('\n')}`)
  }
})

test('a missing answer leaves its operation or option unproven', () => {
  for (const [pick, problem] of [
    [(one) => one.path.includes('breadcrumbs=yes'), 'files.list with breadcrumbs=yes'],
    [(one) => isPath('/v2/account/info')(one) && !one.path.includes('pas='), 'account.info without pas'],
    [isPath('/v2/config'), 'config'],
    [(one) => /^\/v2\/files\/\d+(\?|$)/.test(one.path), 'files.details'],
    [isPath('/v2/files/move'), 'files.move'],
  ]) {
    const { status, news } = run(failAll(pick))
    assert.equal(status, 1, problem)
    assert.equal(news.filter((line) => line.endsWith(`no question covers ${problem}`)).length, 1, news.join('\n'))
  }
  // An answer of one side alone proves nothing.
  const { news } = run(({ live }) => failAll(isPath('/v2/config'))({ live }))
  assert.ok(news.some((line) => line.endsWith('no question covers config')), news.join('\n'))
})

test('a known difference covers only its own fields', () => {
  const last = 'next video after the last one'
  const change = (more) => ({ live }) => {
    const question = find(live, last)
    question.status = 200
    question.body = { json: { status: 'OK', next_file: {}, ...more } }
  }
  const { status, news, known } = run(change({}))
  assert.deepEqual(news, [])
  assert.equal(status, 0)
  assert.ok(known.length > 0 && known.every((line) => line.includes(`(${last})`)))
  const other = run(change({ more: 1 }))
  assert.equal(other.status, 1)
  assert.equal(other.news.length, 1)
  assert.match(other.news[0], /body more is missing in putemu/)
})
