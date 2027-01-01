// Packs and checks the npm package of a release from the checkout root.
import { resolve } from 'node:path'

import { checkPackage, packPackage } from './npm.mjs'

const USAGE = 'Usage: node npm/pack/main.mjs <version> <folder>'

function parseVersion(text) {
  const isVersion = /^(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}$/.test(text)
  const parts = text.split('.').map(Number)
  if (!isVersion || !parts.every(Number.isSafeInteger)) throw new Error(`${text} is not a version`)
  return parts
}

try {
  if (process.argv.length !== 4) {
    console.error(USAGE)
    process.exitCode = 2
  } else {
    const [version, folder] = process.argv.slice(2)
    parseVersion(version)
    const root = resolve(import.meta.dirname, '../..')
    const file = packPackage(root, version, folder)
    const system = checkPackage(version, folder)
    process.stdout.write(`${file}\nThe package works on ${system.name}\n`)
  }
} catch (error) {
  console.error(`release: ${error.message}`)
  process.exitCode = 1
}
