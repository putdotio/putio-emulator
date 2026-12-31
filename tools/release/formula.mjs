// Writes the Homebrew formula. The tap keeps its old name.
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

import { SYSTEMS, TAG, archiveOf } from './system.mjs'

export const TEMPLATE = readFileSync(new URL('putemu.rb', import.meta.url), 'utf8')
export const RELEASES = 'https://github.com/putdotio/homebrew-tap/releases/download'

export function formula(version, folder, template = TEMPLATE) {
  // Homebrew reads the 64 of arm64 as the version of the archive.
  return SYSTEMS.reduce((text, system) => {
    const archive = readFileSync(join(folder, archiveOf(system, version)))
    return fill(text, system, version, createHash('sha256').update(archive).digest('hex'))
  }, template.replaceAll('<version>', version))
}

export function fill(text, system, version, hash) {
  const places = [`<url ${system.name}>`, `<sha256 ${system.name}>`]
  if (!places.every(place => text.includes(place))) {
    throw new Error(`the formula has no place for ${system.name}`)
  }
  const url = `${RELEASES}/${TAG}${version}/${archiveOf(system, version)}`
  return text.replaceAll(places[0], url).replaceAll(places[1], hash)
}
