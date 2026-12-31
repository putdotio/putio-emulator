import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, readFileSync, renameSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

import { pack } from './archive.mjs'
import { checkout, program, write } from './fixture.mjs'
import { LINUX_ARM, LINUX_X64, MAC, SYSTEMS, archiveOf } from './system.mjs'
import { run } from './tasks.mjs'

const VERSION = '1.2.3'

function release(t) {
  const root = checkout(t)
  const folder = join(root, 'release')
  for (const system of SYSTEMS) {
    write(root, `built/${system.name}`, program(system))
    if (system !== MAC) pack(root, system, VERSION, join(root, 'built', system.name), folder)
  }
  assert.equal(
    run(root, ['pack-macos', VERSION, join(root, 'built', MAC.name), folder]),
    `${join(folder, archiveOf(MAC, VERSION))}\n`,
  )
  write(root, 'release/notes.md', '## New\n\n- Play a video\n')
  return { root, folder }
}

test('finish writes the formula of three fine archives', t => {
  const { root, folder } = release(t)
  assert.match(run(root, ['finish', VERSION, folder]), /are fine/)
  const formula = readFileSync(join(folder, 'putemu.rb'), 'utf8')
  assert.equal(formula, run(root, ['formula', VERSION, folder]))
  assert.ok(!/<(?:url|sha256|version)/.test(formula))
  for (const system of SYSTEMS) {
    const archive = readFileSync(join(folder, archiveOf(system, VERSION)))
    assert.ok(formula.includes(createHash('sha256').update(archive).digest('hex')), system.name)
  }
})

test('finish writes nothing for bad notes, or a missing or swapped archive', t => {
  const { root, folder } = release(t)
  const finish = () => run(root, ['finish', VERSION, folder])
  write(root, 'release/notes.md', '- Play in putio-secret\n')
  assert.throws(finish, /the notes has the name of a private repository/)
  write(root, 'release/notes.md', '- Play a video\n')
  renameSync(join(folder, archiveOf(LINUX_ARM, VERSION)), join(folder, archiveOf(LINUX_X64, VERSION)))
  assert.throws(finish, /linux-arm64/)
  assert.ok(!existsSync(join(folder, 'putemu.rb')))
})

test('refuses a bad version and an unknown task', t => {
  const root = checkout(t)
  for (const task of ['formula', 'finish', 'npm']) {
    assert.throws(() => run(root, [task, '1.2', root]), /is not a version/, task)
  }
  assert.throws(() => run(root, ['pack-macos', '1.2', root, root]), /is not a version/)
  assert.throws(() => run(root, ['licenses', 'windows']), /no release for windows/)
  assert.equal(run(root, ['plan', root, '1.2.3']), undefined)
  assert.equal(run(root, ['plan', join(root, 'notes')]), 'version=0.1.0\n')
  const main = spawnSync(process.execPath, [join(import.meta.dirname, 'main.mjs'), 'publish'], { encoding: 'utf8' })
  assert.equal(main.status, 2)
  assert.match(main.stderr, /^Usage: /)
})
