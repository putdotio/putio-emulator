import assert from 'node:assert/strict'
import { readdirSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

import { checkout, write } from './fixture.mjs'
import { libraries } from './licenses.mjs'
import { LINUX_ARM, LINUX_X64, MAC } from './system.mjs'

const names = text => [...text.matchAll(/^={79}\n\n- (.*)\n$/gm)].map(([, name]) => name)

test('release::licenses::names_each_library_inside_the_program_and_no_test_library', t => {
  const root = checkout(t)
  const linux = libraries(root, LINUX_X64)
  assert.equal(linux, libraries(root, LINUX_ARM))
  assert.deepEqual(names(linux), ['Blood', 'musl', 'Blood-third-party', 'Unicode', 'compiler-rt', 'libgcc'])
  assert.deepEqual(names(libraries(root, MAC)), ['Blood', 'Blood-third-party', 'Unicode', 'compiler-rt'])
  for (const part of ['Rich Felker', 'UNICODE LICENSE V3', 'FDLIBM', 'GCC RUNTIME LIBRARY EXCEPTION']) {
    assert.ok(linux.includes(part), part)
  }
})

test('the Linux texts have the order of the package script', t => {
  const extra = readdirSync(join(import.meta.dirname, 'licenses/extra')).sort()
  assert.deepEqual(
    names(libraries(checkout(t), LINUX_X64)).slice(2),
    extra.map(file => file.replace(/\.txt$/, '')),
  )
})

test('stops at a library or a compiler without its license here', t => {
  const root = checkout(t)
  write(root, 'app/package.lock', 'Lock {\n  deps: [\n    LockedDep {\n      name: "other"\n      url: "https://example.com/other.git"\n    }\n  ]\n}\n')
  assert.throws(() => libraries(root, MAC), /other has no license file/)
  const newer = checkout(t)
  write(newer, 'app/package.blood', 'Package {\n    toolchain: "0.0.29"\n}\n')
  assert.throws(() => libraries(newer, MAC), /the program uses 0\.0\.29/)
})
