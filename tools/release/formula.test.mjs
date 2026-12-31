import assert from 'node:assert/strict'
import { test } from 'node:test'

import { RELEASES, TEMPLATE, fill } from './formula.mjs'
import { LINUX_ARM, LINUX_X64, MAC } from './system.mjs'

test('release::formula::each_system_gets_its_own_archive', () => {
  let formula = TEMPLATE
  for (const [system, hash] of [[MAC, 'a'], [LINUX_ARM, 'b'], [LINUX_X64, 'c']]) {
    formula = fill(formula, system, '1.2.3', hash)
    const url = `url "${RELEASES}/putemu-v1.2.3/putemu-1.2.3-${system.name}.tar.gz"\n`
    const [, after] = formula.split(url)
    const next = after.split('\n').find(line => line.includes('sha256'))
    assert.equal(next.trim(), `sha256 "${hash}"`)
  }
  assert.throws(() => fill(formula, MAC, '1.2.3', 'a'), /no place for macos-arm64/)
})

test('the formula keeps its name and installs both commands', () => {
  assert.match(TEMPLATE, /^class Putemu < Formula$/m)
  assert.match(TEMPLATE, /bin\.install "putilator"\n\s+bin\.install_symlink bin\/"putilator" => "putemu"/)
})
