// Packs the archives of a release for npm. The packages keep their old name.
// This is the only npm-specific JavaScript boundary: archives and byte scans go
// through the prebuilt Blood helper named by PUTILATOR_ARCHIVE.
import { execFileSync } from 'node:child_process'
import {
  chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, writeFileSync,
} from 'node:fs'
import { extname, isAbsolute, join, resolve } from 'node:path'

const NAME = '@putdotio/emulator'
const MAIN = 'emulator'
const BUNDLED = 'BUNDLED-LICENSES.txt'
const SHARED = ['homepage', 'bugs', 'license', 'author', 'repository', 'publishConfig']
const PROGRAM = 'putilator'
const ALIAS = 'putemu'
const LICENSE = 'LICENSE'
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

/**
 * Writes one package for each system and one that picks between them. The build
 * of `npm/` has to be there. The last package needs the others.
 */
export function packPackages(root, version, folder) {
  const packages = join(folder, 'npm')
  if (existsSync(packages)) throw new Error(`${packages} exists already`)
  try {
    return writePackages(root, version, folder, packages)
  } catch (error) {
    // A part of the packages would only stop the next try.
    rmSync(packages, { recursive: true, force: true })
    throw error
  }
}

function writePackages(root, version, folder, packages) {
  const shared = readJson(join(root, 'npm/package.json'))
  for (const system of SYSTEMS) {
    writeSystem(root, shared, version, system, packages, folder)
  }
  writeMain(root, shared, version, join(packages, MAIN))
  const env = { npm_config_cache: join(packages, 'cache'), npm_config_offline: 'true' }
  const files = [...SYSTEMS.map(system => system.npm), MAIN].map(name => {
    const from = join(packages, name)
    for (const entry of readdirSync(from, { withFileTypes: true })) {
      const file = join(from, entry.name)
      if (entry.isFile() && entry.name !== PROGRAM) scan(file, file)
    }
    const args = ['pack', '--silent', '--ignore-scripts', '--pack-destination', '..']
    const made = output('npm', args, from, env).trim()
    const file = join(packages, `${name}.tgz`)
    renameSync(join(packages, made), file)
    return file
  })
  rmSync(join(packages, 'cache'), { recursive: true, force: true })
  return files
}

/** Installs the packages of this system in an empty folder and uses them there. */
export function checkPackages(version, folder, native = `${process.platform}-${process.arch}`) {
  const packages = realpathSync(join(folder, 'npm'))
  const system = SYSTEMS.find(system => system.npm === native)
  if (!system) throw new Error('no package for this system')
  const empty = mkdtempSync(join(packages, 'installed-'))
  try {
    writeFileSync(join(empty, 'package.json'), '{ "type": "module" }')
    // Nothing here asks the registry: the packages are not there yet.
    const env = { npm_config_cache: join(empty, 'cache'), npm_config_offline: 'true' }
    const files = [system.npm, MAIN].map(name => join(packages, `${name}.tgz`))
    const install = ['install', '--silent', '--no-audit', '--no-fund', '--ignore-scripts']
    output('npm', [...install, ...files], empty, env)
    for (const name of [PROGRAM, ALIAS]) {
      const shown = output('npx', ['--no-install', name, '--version'], empty, env).trim()
      if (shown !== `${name} ${version}`) throw new Error(`the installed ${name} is ${shown}`)
    }
    writeFileSync(join(empty, 'use.js'), `import { startPutemu, startPutilator } from '${NAME}';
      import { createRequire } from 'node:module';
      const require = createRequire(import.meta.url);
      const pkg = '${NAME}-${system.npm}';
      if (require.resolve(pkg + '/putemu') !== require.resolve(pkg + '/putilator')) {
        throw new Error('the old and new names must resolve to one executable');
      }
      for (const start of [startPutilator, startPutemu]) {
        const emulator = await start();
        const world = await emulator.openWorld();
        await fetch(world.url + '/v2/files/list?oauth_token=' + world.token);
        console.log((await world.log())[0].status);
        await emulator.stop();
      }`)
    if (output(process.execPath, ['use.js'], empty).trim() !== '200\n200') {
      throw new Error('the installed package does not answer')
    }
  } finally {
    rmSync(empty, { recursive: true, force: true })
  }
  return system
}

function writeSystem(root, shared, version, system, packages, folder) {
  const [os, cpu] = system.npm.split('-')
  const name = `${NAME}-${system.npm}`
  const destination = join(packages, system.npm)
  unpack(root, system, version, folder, destination)
  // npm omits symlinks. Preserve the old require.resolve path through package exports.
  chmodSync(join(destination, PROGRAM), 0o755)
  writeFileSync(join(destination, 'README.md'), `# ${name}\n\nInstall [${NAME}](https://www.npmjs.com/package/${NAME}). It picks the program for your system.\n`)
  writePackage(destination, {
    name,
    version,
    exports: { './putemu': './putilator', './*': './*' },
    description: `The program of ${NAME} for ${system.npm}`,
    ...Object.fromEntries(SHARED.map(key => [key, shared[key]])),
    os: [os],
    cpu: [cpu],
    preferUnplugged: true,
  })
}

function writeMain(root, shared, version, folder) {
  const source = join(root, 'npm')
  const build = join(source, 'dist')
  const { devDependencies: _, scripts: __, ...content } = shared
  for (const name of [PROGRAM, ALIAS]) {
    if (!content.bin?.[name]) throw new Error(`npm/package.json misses the command ${name}`)
  }
  if (!existsSync(build)) throw new Error('build npm/ first')
  mkdirSync(join(folder, 'dist'), { recursive: true })
  for (const name of readdirSync(build)) {
    if (['', '.json'].includes(extname(name))) continue
    const file = join(build, name)
    scan(file, file)
    copyFileSync(file, join(folder, 'dist', name))
  }
  copyFileSync(join(source, 'README.md'), join(folder, 'README.md'))
  copyFileSync(join(root, LICENSE), join(folder, LICENSE))
  writeFileSync(join(folder, BUNDLED), bundled(source))
  writePackage(folder, {
    ...content,
    version,
    optionalDependencies: Object.fromEntries(
      SYSTEMS.map(system => [`${NAME}-${system.npm}`, version]),
    ),
    files: [...content.files, BUNDLED],
  })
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
