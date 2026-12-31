import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

import { pack } from './archive.mjs'
import { checkout, program, temporary, write } from './fixture.mjs'
import { checkPackages, library, packPackages } from './npm.mjs'
import { SYSTEMS, output } from './system.mjs'

const VERSION = '1.2.3'
// It stands in for the build of npm/, so the test needs no other package.
const BIN = `#!/usr/bin/env node
import { basename } from 'node:path'
console.log(basename(process.argv[1]) + ' ${VERSION}')
`
const INDEX = `import { createServer } from 'node:http'
import { createRequire } from 'node:module'
export const startPutilator = async () => {
  createRequire(import.meta.url).resolve('@putdotio/emulator-' + process.platform + '-' + process.arch + '/putilator')
  const log = []
  const server = createServer((_, reply) => { log.push({ status: 200 }); reply.end() })
  await new Promise(done => server.listen(0, '127.0.0.1', done))
  const url = 'http://127.0.0.1:' + server.address().port
  return {
    openWorld: async () => ({ url, token: 'x', log: async () => log }),
    stop: async () => { server.closeAllConnections(); server.close() },
  }
}
export const startPutemu = startPutilator
`

function release(t, { bin = { putilator: 'dist/bin.js', putemu: 'dist/bin.js' }, index = INDEX } = {}) {
  const root = checkout(t)
  const json = (file, content) => write(root, file, JSON.stringify(content))
  json('npm/package.json', {
    name: '@putdotio/emulator', version: '0.0.0', license: 'MIT', type: 'module', bin,
    homepage: 'https://example.com', bugs: {}, author: 'Robin', repository: {},
    publishConfig: { access: 'public' }, exports: { '.': './dist/index.js' }, files: ['dist/*.js'],
    scripts: { prepack: 'exit 1' }, devDependencies: { effect: '1' },
  })
  write(root, 'npm/README.md', 'Read me')
  write(root, 'npm/dist/bin.js', BIN)
  write(root, 'npm/dist/index.js', index)
  json('npm/dist/meta.json', { inputs: { 'node_modules/@a/b/c.js': {}, 'src/index.ts': {} } })
  write(root, 'npm/node_modules/@a/b/LICENSE', 'Text of b\n')
  const folder = join(root, 'release')
  for (const system of SYSTEMS) {
    write(root, `built-${system.name}`, program(system))
    pack(root, system, VERSION, join(root, `built-${system.name}`), folder)
  }
  return { root, folder }
}

test('release::npm::finds_the_library_of_a_built_file', () => {
  for (const [path, name] of [
    ['node_modules/effect/dist/Effect.js', 'effect'],
    ['node_modules/@a/b/c.js', '@a/b'],
    ['node_modules/a/node_modules/b/c.js', 'b'],
    ['src/index.ts', undefined],
  ]) {
    assert.equal(library(path), name, path)
  }
})

test('the packages keep their names, and the last one installs both commands', t => {
  const { root, folder } = release(t)
  const files = packPackages(root, VERSION, folder)
  assert.deepEqual(
    files.map(file => file.slice(join(folder, 'npm/').length)),
    ['darwin-arm64.tgz', 'linux-arm64.tgz', 'linux-x64.tgz', 'emulator.tgz'],
  )
  const [mac, , , main] = files.map(file => {
    const open = temporary(t)
    output('tar', ['-xzf', file, '--strip-components=1'], open)
    return { open, content: JSON.parse(readFileSync(join(open, 'package.json'), 'utf8')) }
  })
  assert.equal(mac.content.name, '@putdotio/emulator-darwin-arm64')
  assert.deepEqual([mac.content.os, mac.content.cpu], [['darwin'], ['arm64']])
  assert.ok(readFileSync(join(mac.open, 'putilator')).equals(program(SYSTEMS[0])))
  assert.ok(readFileSync(join(mac.open, 'LIBRARY-LICENSES.txt'), 'utf8').includes('- Blood\n'))
  assert.equal(main.content.name, '@putdotio/emulator')
  assert.equal(main.content.version, VERSION)
  assert.deepEqual(main.content.optionalDependencies, {
    '@putdotio/emulator-darwin-arm64': VERSION,
    '@putdotio/emulator-linux-arm64': VERSION,
    '@putdotio/emulator-linux-x64': VERSION,
  })
  assert.equal(main.content.scripts, undefined)
  assert.equal(main.content.devDependencies, undefined)
  assert.ok(readFileSync(join(main.open, 'BUNDLED-LICENSES.txt'), 'utf8').endsWith('- @a/b\n\nText of b\n'))
  const native = `${process.platform}-${process.arch}`
  assert.equal(checkPackages(VERSION, folder).npm, native)
  assert.throws(() => checkPackages('1.2.4', folder), /the installed putilator is putilator 1\.2\.3/)
  assert.throws(() => checkPackages(VERSION, folder, 'win32-x64'), /no package for this system/)
  assert.throws(() => packPackages(root, VERSION, folder), /exists already/)
})

test('stops a package that misses a command or shows something private', t => {
  const old = release(t, { bin: { putemu: 'dist/bin.js' } })
  assert.throws(() => packPackages(old.root, VERSION, old.folder), /misses the command putilator/)
  const open = release(t, { index: '// /home/robin/npm/src/index.ts' })
  assert.throws(() => packPackages(open.root, VERSION, open.folder), /a home folder/)
})
