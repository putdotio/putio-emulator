// Collects the license texts of everything inside a program.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

import { isLinux } from './system.mjs'

// The texts in licenses/ are those of this compiler. Check them when it changes.
const BLOOD = '0.0.28'
const BLOOD_PACKAGES = 'https://github.com/anomalyco/blood.git'

// tools/package/package.sh writes Blood and musl, then the texts of licenses/extra by name.
const LIBRARIES = [
  { name: 'Blood', file: 'Blood.txt' },
  { name: 'musl', file: 'musl.txt', onlyLinux: true },
  { name: 'Blood-third-party', file: 'extra/Blood-third-party.txt' },
  { name: 'Unicode', file: 'extra/Unicode.txt' },
  { name: 'compiler-rt', file: 'extra/compiler-rt.txt' },
  { name: 'libgcc', file: 'extra/libgcc.txt', onlyLinux: true },
]

/** The text that an archive for this system must hold. */
export function libraries(root, system) {
  checkSources(root)
  const sections = LIBRARIES.filter(({ onlyLinux }) => isLinux(system) || !onlyLinux)
    .map(({ name, file }) => {
      const text = readFileSync(new URL(`licenses/${file}`, import.meta.url), 'utf8')
      return `\n${'='.repeat(79)}\n\n- ${name}\n\n${text}`
    })
  return `putilator contains these libraries.\n${sections.join('')}`
}

/** Stops when the program can hold a library that has no text here. */
function checkSources(root) {
  const read = file => readFileSync(join(root, 'app', file), 'utf8')
  const toolchain = read('package.blood').match(/^\s*toolchain: "([^"]*)"/m)?.[1]
  if (toolchain !== BLOOD) {
    throw new Error(`the licenses are those of Blood ${BLOOD}, and the program uses ${toolchain}`)
  }
  for (const [, body] of read('package.lock').matchAll(/\bLockedDep\s*\{([^}]*)\}/g)) {
    const [name, url] = ['name', 'url'].map(key =>
      body.match(new RegExp(`^\\s*${key}: "([^"]*)"`, 'm'))?.[1])
    if (url !== BLOOD_PACKAGES) throw new Error(`${name} has no license file`)
  }
}
