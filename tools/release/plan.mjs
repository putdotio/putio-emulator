// Reads the next version and its notes from the commit titles.
import { readFileSync } from 'node:fs'

import { title as checkTitle } from './scan.mjs'
import { output } from './system.mjs'

// Only a commit that changes one of these changes what users install.
const PROGRAM = [
  'app',
  ':(exclude,glob)app/*_tests.blood',
  ':(exclude)app/package.lock',
  'assets',
  'situations',
  // The filename casing tables are compiled into the executable.
  'tools/embed/unicode.blood',
  'tools/release/putemu.rb',
  // Where the program was before. A release can still follow one from there.
  'Cargo.toml',
  'crates/putemu/Cargo.toml',
  'crates/putemu/assets',
  'crates/putemu/situations',
  'crates/putemu/src',
  'xtask/src/release/putemu.rb',
]
const FIRST = '0.1.0'
export const FIRST_NOTES = readFileSync(new URL('first.md', import.meta.url), 'utf8')

const FIX = 0
const FEATURE = 1
const BREAKING = 2
const SECTIONS = [[BREAKING, 'Breaking changes'], [FEATURE, 'New'], [FIX, 'Fixed']]

export function parseVersion(text) {
  const isVersion = /^(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}$/.test(text)
  const parts = text.split('.').map(Number)
  if (!isVersion || !parts.every(Number.isSafeInteger)) throw new Error(`${text} is not a version`)
  return parts
}

/** Before 1.0.0 a breaking change raises the second number. */
export function after(version, kind) {
  const [major, minor, patch] = parseVersion(version)
  if (kind === BREAKING && major > 0) return `${major + 1}.0.0`
  return kind === FIX ? `${major}.${minor}.${patch + 1}` : `${major}.${minor + 1}.0`
}

/** Gives nothing when nothing changed for users. `last` has a version and a commit. */
export function next(root, last, rehearse = false) {
  if (!last) return { version: FIRST, notes: FIRST_NOTES }
  parseVersion(last.version)
  if (!/^[0-9a-f]{7,64}$/.test(last.commit)) throw new Error('the last release has no commit')
  try {
    output('git', ['merge-base', '--is-ancestor', last.commit, 'HEAD'], root)
  } catch (cause) {
    throw new Error('the commit of the last release is not in this history', { cause })
  }
  const log = ['log', '--reverse', '--format=%s', `${last.commit}..HEAD`, '--', ...PROGRAM]
  const changes = output('git', log, root).split('\n').map(change).filter(Boolean)
  if (changes.length > 0) {
    const kind = Math.max(...changes.map(({ kind }) => kind))
    return { version: after(last.version, kind), notes: notes(changes) }
  }
  return rehearse ? { version: after(last.version, FIX), notes: 'A rehearsal.\n' } : undefined
}

/**
 * Reads a title such as `feat(scope)!: text (#1)`. A title that changes
 * nothing for users gives nothing.
 */
export function change(title) {
  const [, name, scope, breaking, text] = title.match(/^(.*?)(?:\((.*?)\))?(!?): (.*)$/) ?? []
  if (name === undefined || name.includes('(') || scope === 'deps') return undefined
  const kind = breaking ? BREAKING : { feat: FEATURE, fix: FIX }[name]
  return kind === undefined ? undefined : { kind, text: sentence(text) }
}

/** Cuts every number of an issue and starts with a capital letter. */
function sentence(title) {
  let text = title
  for (let range = issue(text); range; range = issue(text)) {
    text = text.slice(0, range[0]) + text.slice(range[1])
  }
  const [first = '', ...letters] = text.trim()
  return first.toUpperCase() + letters.join('')
}

/** Finds a number such as `#1`, with the whole bracket around it. */
function issue(text) {
  for (const { 0: number, index } of text.matchAll(/#\d+(?![\d\p{Alphabetic}\p{N}])/gu)) {
    const end = index + number.length
    const open = text.slice(0, index).match(/\([^()]*$/)
    const close = text.slice(end).match(/^[^()]*\)/)
    const [from, to] = open && close ? [open.index, end + close[0].length] : [index, end]
    return [text.slice(0, from).trimEnd().length, to]
  }
  return undefined
}

/** A title that is not fit for the public still counts for the version. */
export function notes(changes) {
  const fit = changes.filter(({ text }) => {
    try {
      checkTitle(text)
      return true
    } catch (error) {
      console.error(`Left out of the notes: ${text} (${error.message})`)
      return false
    }
  })
  const sections = SECTIONS.map(([kind, name]) => {
    const lines = fit.filter(change => change.kind === kind).map(({ text }) => `- ${text}\n`)
    return lines.length > 0 ? `## ${name}\n\n${lines.join('')}` : ''
  })
  return sections.filter(Boolean).join('\n') || 'Other changes\n'
}
