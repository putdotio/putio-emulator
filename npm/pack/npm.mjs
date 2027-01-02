// Packs the archives of a release into one npm package.
// This is the only npm-specific JavaScript boundary: archives and byte scans go
// through the prebuilt Blood helper named by PUTILATOR_ARCHIVE.
import { execFileSync } from 'node:child_process'
import {
  chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, writeFileSync,
} from 'node:fs'
import { extname, isAbsolute, join, resolve } from 'node:path'

const NAME = '@putdotio/emulator'
const PACKAGE = 'package.tgz'
const BUNDLED = 'BUNDLED-LICENSES.txt'
const PROGRAM = 'putilator'
const LICENSE = 'LICENSE'
const LIBRARIES = 'LIBRARY-LICENSES.txt'
const SYSTEMS = [
  { name: 'macos-arm64', npm: 'darwin-arm64' },
  { name: 'linux-arm64', npm: 'linux-arm64' },
  { name: 'linux-x64', npm: 'linux-x64' },
]

const readJson = file => JSON.parse(readFileSync(file, 'utf8'))
const writePackage = (folder, content) =>
  writeFileSync(join(folder, 'package.json'), `${JSON.stringify(content, null, 2)}\n`)

/** Runs a program and returns what it prints. */
function output(program, args, cwd, env = {}) {
  const { PATH, HOME, TMPDIR } = process.env
  try {
    return execFileSync(program, args, {
      cwd,
      encoding: 'utf8',
      env: { PATH, HOME, TMPDIR, ...env },
      maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
    })
  } catch (cause) {
    throw new Error(`${program} failed: ${cause.stderr || cause.message}`, { cause })
  }
}

function helper() {
  const path = process.env.PUTILATOR_ARCHIVE
  if (!path || !isAbsolute(path)) {
    throw new Error('set PUTILATOR_ARCHIVE to the absolute path of the archive helper')
  }
  return path
}

function unpack(root, system, version, folder, destination) {
  mkdirSync(destination, { recursive: true })
  output(helper(), ['unpack', system.name, version, resolve(folder), resolve(destination), root], root)
}

function scan(name, file) {
  output(helper(), ['scan', name, file], process.cwd())
}

/** Writes one package with the programs of all systems. The build of `npm/` has to be there. */
export function packPackage(root, version, folder) {
  const work = join(folder, 'npm')
  if (existsSync(work)) throw new Error(`${work} exists already`)
  try {
    const from = join(work, 'package')
    writeMain(root, version, from)
    for (const system of SYSTEMS) writeProgram(root, version, system, folder, work, from)
    const env = { npm_config_cache: join(work, 'cache'), npm_config_offline: 'true' }
    const args = ['pack', '--silent', '--ignore-scripts', '--pack-destination', '..']
    const made = output('npm', args, from, env).trim()
    const file = join(work, PACKAGE)
    renameSync(join(work, made), file)
    for (const name of ['archives', 'cache']) rmSync(join(work, name), { recursive: true, force: true })
    return file
  } catch (error) {
    // A part of the package would only stop the next try.
    rmSync(work, { recursive: true, force: true })
    throw error
  }
}

/** Installs the package in an empty folder and uses it there. */
export function checkPackage(version, folder, native = `${process.platform}-${process.arch}`) {
  const work = realpathSync(join(folder, 'npm'))
  const system = SYSTEMS.find(system => system.npm === native)
  if (!system) throw new Error('no program for this system')
  const empty = mkdtempSync(join(work, 'installed-'))
  try {
    writeFileSync(join(empty, 'package.json'), '{ "type": "module" }')
    // Nothing here asks the registry.
    const env = { npm_config_cache: join(empty, 'cache'), npm_config_offline: 'true' }
    const install = ['install', '--silent', '--no-audit', '--no-fund', '--ignore-scripts']
    output('npm', [...install, join(work, PACKAGE)], empty, env)
    const shown = output('npx', ['--no-install', PROGRAM, '--version'], empty, env).trim()
    if (shown !== `${PROGRAM} ${version}`) throw new Error(`the installed ${PROGRAM} is ${shown}`)
    writeFileSync(join(empty, 'use.js'), `import { startPutilator } from '${NAME}';
      const emulator = await startPutilator();
      const world = await emulator.openWorld();
      await fetch(world.url + '/v2/files/list?oauth_token=' + world.token);
      console.log((await world.log())[0].status);
      await emulator.stop();`)
    if (output(process.execPath, ['use.js'], empty).trim() !== '200') {
      throw new Error('the installed package does not answer')
    }
  } finally {
    rmSync(empty, { recursive: true, force: true })
  }
  return system
}

function writeProgram(root, version, system, folder, work, from) {
  const opened = join(work, 'archives', system.npm)
  unpack(root, system, version, folder, opened)
  const destination = join(from, 'programs', system.npm)
  mkdirSync(destination, { recursive: true })
  for (const [name, mode] of [[PROGRAM, 0o755], [LIBRARIES, 0o644]]) {
    copyFileSync(join(opened, name), join(destination, name))
    chmodSync(join(destination, name), mode)
  }
}

function writeMain(root, version, folder) {
  const source = join(root, 'npm')
  const build = join(source, 'dist')
  const { devDependencies: _, scripts: __, ...content } = readJson(join(source, 'package.json'))
  if (!content.bin?.[PROGRAM]) throw new Error(`npm/package.json misses the command ${PROGRAM}`)
  if (!existsSync(build)) throw new Error('build npm/ first')
  mkdirSync(join(folder, 'dist'), { recursive: true })
  for (const name of readdirSync(build)) {
    if (['', '.json'].includes(extname(name))) continue
    const file = join(build, name)
    scan(file, file)
    copyFileSync(file, join(folder, 'dist', name))
  }
  copyFileSync(join(source, 'README.md'), join(folder, 'README.md'))
  mkdirSync(join(folder, 'assets'), { recursive: true })
  copyFileSync(join(source, 'assets/icon.png'), join(folder, 'assets/icon.png'))
  copyFileSync(join(root, LICENSE), join(folder, LICENSE))
  writeFileSync(join(folder, BUNDLED), bundled(source))
  writePackage(folder, { ...content, version })
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const file = join(folder, entry.name)
    if (entry.isFile()) scan(file, file)
  }
}

/** The license of every library inside the built files. */
function bundled(source) {
  const { inputs } = readJson(join(source, 'dist/meta.json'))
  if (!inputs) throw new Error('the build has no inputs')
  const names = [...new Set(Object.keys(inputs).map(library).filter(Boolean))].sort()
  const texts = names.map(name => {
    try {
      const text = readFileSync(join(source, 'node_modules', name, LICENSE), 'utf8').trim()
      return `\n${'='.repeat(79)}\n\n- ${name}\n\n${text}\n`
    } catch (cause) {
      throw new Error(`${name} has no license file`, { cause })
    }
  })
  return `The built files contain these libraries.\n${texts.join('')}`
}

/** The name in a path such as `node_modules/@scope/name/dist/x.js`. */
export function library(path) {
  return path.match(/^.*node_modules\/(@[^/]*\/[^/]*|[^/]*)/)?.[1]
}
