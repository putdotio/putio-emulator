// The systems that get an archive, and the names of everything in a release.
import { execFileSync } from 'node:child_process'

export const MAC = { name: 'macos-arm64', npm: 'darwin-arm64' }
export const LINUX_ARM = { name: 'linux-arm64', npm: 'linux-arm64', machine: 183 }
export const LINUX_X64 = { name: 'linux-x64', npm: 'linux-x64', machine: 62 }
export const SYSTEMS = [MAC, LINUX_ARM, LINUX_X64]

export const PROGRAM = 'putilator'
export const ALIAS = 'putemu'
export const LICENSE = 'LICENSE'
export const LIBRARIES = 'LIBRARY-LICENSES.txt'

// Releases of the tap are found by this tag, also those from before the new name.
export const TAG = 'putemu-v'
export const FORMULA = 'putemu.rb'

export const isLinux = system => system !== MAC
// Clients download archives by the old name.
export const folderOf = (system, version) => `${ALIAS}-${version}-${system.name}`
export const archiveOf = (system, version) => `${folderOf(system, version)}.tar.gz`

/** Runs a program and returns what it prints. */
export function output(program, args, cwd, env = {}) {
  const { PUTIO_TEST_TOKEN: _, ...inherited } = process.env
  try {
    return execFileSync(program, args, {
      cwd,
      encoding: 'utf8',
      env: { ...inherited, ...env },
      maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
    })
  } catch (cause) {
    throw new Error(`${program} failed: ${cause.stderr || cause.message}`, { cause })
  }
}
