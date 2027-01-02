import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import {
  copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync,
  statSync, writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { test } from 'node:test'

import { checkPackage, library, packPackage } from './npm.mjs'

const VERSION = '1.2.3'
const REPOSITORY = resolve(import.meta.dirname, '../..')
const SYSTEMS = [
  { name: 'macos-arm64', npm: 'darwin-arm64' },
  { name: 'linux-arm64', npm: 'linux-arm64' },
  { name: 'linux-x64', npm: 'linux-x64' },
]
const PROGRAM = 'putilator'
const README = `<div align="center">
  <p>
    <img src="assets/icon.png" width="72" alt="put.io Boncuk logo">
  </p>

  <h1>@putdotio/emulator</h1>
</div>

putilator runs the put.io API offline for client tests.
`
const IMAGE = Buffer.from('89504e470d0a1a0a', 'hex')

// It stands in for the build of npm/, so the test needs no other package.
const BIN = `#!/usr/bin/env node
import { basename } from 'node:path'
console.log(basename(process.argv[1]) + ' ${VERSION}')
`
const INDEX = `import { accessSync, constants } from 'node:fs'
import { createServer } from 'node:http'
export const startPutilator = async () => {
  accessSync(new URL('../programs/' + process.platform + '-' + process.arch + '/putilator', import.meta.url), constants.X_OK)
  const log = []
  const server = createServer((_, reply) => { log.push({ status: 200 }); reply.end() })
  await new Promise(done => server.listen(0, '127.0.0.1', done))
  const url = 'http://127.0.0.1:' + server.address().port
  return {
    openWorld: async () => ({ url, token: 'x', log: async () => log }),
    stop: async () => { server.closeAllConnections(); server.close() },
  }
}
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

function release(t, { bin = { putilator: 'dist/bin.js' }, index = INDEX } = {}) {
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
    publishConfig: { access: 'public' }, exports: { '.': './dist/index.js' },
    files: ['assets', 'dist/*.js', 'programs', 'BUNDLED-LICENSES.txt'],
    scripts: { prepack: 'exit 1' }, devDependencies: { effect: '1' },
  })
  write(root, 'npm/README.md', README)
  write(root, 'npm/assets/icon.png', IMAGE)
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

test('one package has the program of every archive and installs the command', t => {
  const { root, folder } = release(t)
  const file = packPackage(root, VERSION, folder)
  assert.equal(file, join(folder, 'npm/package.tgz'))
  const open = temporary(t)
  output('tar', ['-xzf', file, '--strip-components=1'], open)
  const content = JSON.parse(readFileSync(join(open, 'package.json'), 'utf8'))
  assert.deepEqual(readdirSync(join(open, 'programs')).sort(), SYSTEMS.map(({ npm }) => npm).sort())
  for (const system of SYSTEMS) {
    const name = `putilator-${VERSION}-${system.name}`
    const source = temporary(t)
    output('tar', ['-xzf', join(folder, `${name}.tar.gz`)], source)
    const programs = join('programs', system.npm)
    for (const [original, packed] of [
      [PROGRAM, join(programs, PROGRAM)],
      ['LIBRARY-LICENSES.txt', join(programs, 'LIBRARY-LICENSES.txt')],
      ['LICENSE', 'LICENSE'],
    ]) {
      const expected = readFileSync(join(source, name, original))
      assert.ok(readFileSync(join(open, packed)).equals(expected), `${name}/${original}`)
    }
    assert.equal(statSync(join(open, programs, PROGRAM)).mode & 0o111, 0o111, name)
  }
  const libraries = readFileSync(join(open, 'programs/darwin-arm64/LIBRARY-LICENSES.txt'), 'utf8')
  assert.ok(libraries.includes('- Blood\n'))
  assert.equal(content.name, '@putdotio/emulator')
  assert.equal(content.version, VERSION)
  for (const key of ['scripts', 'devDependencies', 'optionalDependencies']) {
    assert.equal(content[key], undefined, key)
  }
  assert.ok(readFileSync(join(open, 'BUNDLED-LICENSES.txt'), 'utf8').endsWith('- @a/b\n\nText of b\n'))
  assert.equal(readFileSync(join(open, 'README.md'), 'utf8'), README)
  assert.ok(readFileSync(join(open, 'assets/icon.png')).equals(IMAGE))
  const native = `${process.platform}-${process.arch}`
  assert.equal(checkPackage(VERSION, folder).npm, native)
  assert.throws(() => checkPackage('1.2.4', folder), /the installed putilator is putilator 1\.2\.3/)
  assert.throws(() => checkPackage(VERSION, folder, 'win32-x64'), /no program for this system/)
  assert.throws(() => packPackage(root, VERSION, folder), /exists already/)
})

test('release::npm::the command packs and checks the package from the checkout root', t => {
  const { root, folder } = release(t)
  mkdirSync(join(root, 'npm/pack'), { recursive: true })
  for (const name of ['main.mjs', 'npm.mjs']) {
    copyFileSync(join(REPOSITORY, 'npm/pack', name), join(root, 'npm/pack', name))
  }
  const printed = output(process.execPath, ['npm/pack/main.mjs', VERSION, folder], root)
  const native = `${process.platform}-${process.arch}`
  const system = SYSTEMS.find(system => system.npm === native).name
  assert.equal(printed, `${join(folder, 'npm/package.tgz')}\nThe package works on ${system}\n`)
})

test('packs again after an archive was missing', t => {
  const { root, folder } = release(t)
  for (const { name } of SYSTEMS) {
    const archive = join(folder, `putilator-${VERSION}-${name}.tar.gz`)
    renameSync(archive, `${archive}.away`)
    assert.throws(() => packPackage(root, VERSION, folder), new RegExp(`${name}.*`))
    assert.ok(!existsSync(join(folder, 'npm')), name)
    renameSync(`${archive}.away`, archive)
  }
  assert.ok(existsSync(packPackage(root, VERSION, folder)))
})

test('stops a package that misses a command or shows something private', t => {
  const old = release(t, { bin: { other: 'dist/bin.js' } })
  assert.throws(() => packPackage(old.root, VERSION, old.folder), /misses the command putilator/)
  const open = release(t, { index: '// /home/robin/npm/src/index.ts' })
  assert.throws(() => packPackage(open.root, VERSION, open.folder), /a home folder/)
})
