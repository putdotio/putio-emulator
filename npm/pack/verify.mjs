import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import {
  copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { test } from 'node:test'

import { checkPackages, library, packPackages } from './npm.mjs'

const VERSION = '1.2.3'
const REPOSITORY = resolve(import.meta.dirname, '../..')
const SYSTEMS = [
  { name: 'macos-arm64', npm: 'darwin-arm64' },
  { name: 'linux-arm64', npm: 'linux-arm64' },
  { name: 'linux-x64', npm: 'linux-x64' },
]
const PROGRAM = 'putilator'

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

function output(program, args, cwd, env = {}) {
  const { PATH, HOME, TMPDIR, PUTILATOR_ARCHIVE } = process.env
  try {
    return execFileSync(program, args, {
      cwd,
      encoding: 'utf8',
      env: { PATH, HOME, TMPDIR, PUTILATOR_ARCHIVE, ...env },
      maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
    })
  } catch (cause) {
    throw new Error(`${program} failed: ${cause.stderr || cause.message}`, { cause })
  }
}

function temporary(t) {
  const folder = mkdtempSync(join(tmpdir(), 'putilator-release-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  return folder
}

function write(root, file, content) {
  mkdirSync(dirname(join(root, file)), { recursive: true })
  writeFileSync(join(root, file), content)
}

function release(t, { bin = { putilator: 'dist/bin.js', putemu: 'dist/bin.js' }, index = INDEX } = {}) {
  const root = temporary(t)
  const folder = join(root, 'release')
  const fixture = process.env.PUTILATOR_ARCHIVE_FIXTURE
  if (!fixture || !isAbsolute(fixture)) {
    throw new Error('set PUTILATOR_ARCHIVE_FIXTURE to the absolute path of the fixture helper')
  }
  output(fixture, [root, VERSION, folder], REPOSITORY)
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
  const packages = files.map(file => {
    const open = temporary(t)
    output('tar', ['-xzf', file, '--strip-components=1'], open)
    return { open, content: JSON.parse(readFileSync(join(open, 'package.json'), 'utf8')) }
  })
  for (const [index, system] of SYSTEMS.entries()) {
    const name = `putemu-${VERSION}-${system.name}`
    const source = temporary(t)
    output('tar', ['-xzf', join(folder, `${name}.tar.gz`)], source)
    for (const file of [PROGRAM, 'LICENSE', 'LIBRARY-LICENSES.txt']) {
      const original = readFileSync(join(source, name, file))
      assert.ok(readFileSync(join(packages[index].open, file)).equals(original), `${name}/${file}`)
    }
  }
  const [mac, , , main] = packages
  assert.equal(mac.content.name, '@putdotio/emulator-darwin-arm64')
  assert.deepEqual([mac.content.os, mac.content.cpu], [['darwin'], ['arm64']])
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

test('release::npm::the command packs and checks the packages from the checkout root', t => {
  const { root, folder } = release(t)
  mkdirSync(join(root, 'npm/pack'), { recursive: true })
  for (const name of ['main.mjs', 'npm.mjs']) {
    copyFileSync(join(REPOSITORY, 'npm/pack', name), join(root, 'npm/pack', name))
  }
  const printed = output(process.execPath, ['npm/pack/main.mjs', VERSION, folder], root)
  const files = ['darwin-arm64', 'linux-arm64', 'linux-x64', 'emulator']
    .map(name => join(folder, 'npm', `${name}.tgz`))
  const native = `${process.platform}-${process.arch}`
  const system = SYSTEMS.find(system => system.npm === native).name
  assert.equal(printed, `${files.join('\n')}\nThe packages of ${system} work\n`)
})

test('packs again after an archive was missing', t => {
  const { root, folder } = release(t)
  for (const { name } of SYSTEMS) {
    const archive = join(folder, `putemu-${VERSION}-${name}.tar.gz`)
    renameSync(archive, `${archive}.away`)
    assert.throws(() => packPackages(root, VERSION, folder), new RegExp(`${name}.*`))
    assert.ok(!existsSync(join(folder, 'npm')), name)
    renameSync(`${archive}.away`, archive)
  }
  assert.equal(packPackages(root, VERSION, folder).length, 4)
})

test('stops a package that misses a command or shows something private', t => {
  const old = release(t, { bin: { putemu: 'dist/bin.js' } })
  assert.throws(() => packPackages(old.root, VERSION, old.folder), /misses the command putilator/)
  const open = release(t, { index: '// /home/robin/npm/src/index.ts' })
  assert.throws(() => packPackages(open.root, VERSION, open.folder), /a home folder/)
})
