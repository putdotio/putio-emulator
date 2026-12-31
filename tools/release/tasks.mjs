// The tasks of a release.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { hostname } from 'node:os'
import { dirname, join, resolve } from 'node:path'

import { openArchive, pack } from './archive.mjs'
import { formula } from './formula.mjs'
import { libraries } from './licenses.mjs'
import { checkPackages, packPackages } from './npm.mjs'
import { next, parseVersion } from './plan.mjs'
import { text } from './scan.mjs'
import { FORMULA, MAC, SYSTEMS } from './system.mjs'

export const USAGE = `Usage: node tools/release/main.mjs <task>

  plan <folder> [<version> <commit>] [--rehearse]
           Print the next version and write its notes. The version and the
           commit are those of the last release
  licenses <system>
           Print the licenses that the archive for linux-arm64, linux-x64 or
           macos-arm64 must hold
  pack-macos <version> <program> <folder>
           Check the built Mac program, pack it and check the archive.
           tools/package/package.sh does this for Linux
  formula <version> <folder>
           Print the formula for the three archives in the folder
  finish <version> <folder>
           Write the formula, then check the three archives and all public text
  npm <version> <folder>
           Pack the three archives for npm, then install and use the packages`

/** Runs a task and returns what it prints, or nothing for an unknown one. */
export function run(root, [task, ...args]) {
  const isRehearsal = task === 'plan' && args.at(-1) === '--rehearse'
  if (isRehearsal) args.pop()
  switch (`${task} ${args.length}`) {
    case 'plan 1':
    case 'plan 3': {
      const [folder, version, commit] = args
      const release = next(root, version === undefined ? undefined : { version, commit }, isRehearsal)
      if (!release) return ''
      mkdirSync(folder, { recursive: true })
      writeFileSync(join(folder, 'notes.md'), release.notes)
      return `version=${release.version}\n`
    }
    case 'licenses 1': {
      const system = SYSTEMS.find(({ name }) => name === args[0])
      if (!system) throw new Error(`no release for ${args[0]}`)
      return libraries(root, system)
    }
    case 'pack-macos 3': {
      const [version, program, folder] = args
      parseVersion(version)
      const traces = [
        root, process.env.HOME, hostname().split('.')[0], process.env.RUNNER_NAME,
        dirname(resolve(program)),
      ]
      return `${pack(root, MAC, version, program, folder, traces)}\n`
    }
    case 'formula 2':
      parseVersion(args[0])
      return formula(...args)
    case 'finish 2':
      parseVersion(args[0])
      return finish(root, ...args)
    case 'npm 2': {
      parseVersion(args[0])
      const files = packPackages(root, ...args)
      return `${files.join('\n')}\nThe packages of ${checkPackages(...args).name} work\n`
    }
    default:
      return undefined
  }
}

function finish(root, version, folder) {
  for (const system of SYSTEMS) openArchive(root, system, version, folder)
  const written = formula(version, folder)
  text('the formula', written)
  text('the notes', readFileSync(join(folder, 'notes.md'), 'utf8'))
  writeFileSync(join(folder, FORMULA), written)
  return 'The archives, the formula and the notes are fine\n'
}
