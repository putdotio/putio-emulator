// Stops a release that shows something private. The rules for hosts and tokens are
// those of tools/package/scan/scan.blood. Change both.
import { createHash } from 'node:crypto'

const HOMES = ['/Users/', '/home/', '/root/', '/_work/', '/var/folders/']
const PRIVATE_HOSTS = ['.corp', '.lan', '.local']
// Long enough to find them also when a program has no gap after them.
const LONG_PRIVATE_HOSTS = ['.home.arpa', '.internal', '.intranet', '.ts.net']
const PUBLIC_HOSTS = ['api.put.io', 'app.put.io']
// Public text may name these repositories and no other one.
const PUBLIC_REPOSITORIES = [
  'homebrew-tap', 'putio-android', 'putio-cli', 'putio-emulator', 'putio-ios', 'putio-kodi',
  'putio-roku', 'putio-sdk-kotlin', 'putio-sdk-swift', 'putio-sdk-typescript', 'putio-sync',
  'putio-webextension', 'tap',
]
const PREFIXED_TOKEN = /(?:gh[posu]_|github_pat_|glpat-|npm_|ops_|xox[bp]-)[A-Za-z0-9_]{20}/
const CAPITALS = /(?<![A-Z0-9])[A-Z0-9]{20}(?![A-Z0-9])/g
// The parts that can be a host, an address, a repository or a token.
const WORDS = /[A-Za-z0-9._-]{5,}/g
// Tables of Blood 0.0.28 in std/unicode.blood that hold runs of 20 capitals.
const UNICODE_TABLES = new Map([
  [13571, '1dc1089b7a65ce24ffc9e7c449c8639354e40bf80c05c47ebe6527a513d9f2bd'],
  [1853, 'e864833d6ba771fc5597cb969cc5b28183a5fc61ec5dd76976079ea3d6ca961c'],
])

/** Checks any file for a home folder, a private host or a token. */
export function bytes(name, content, isProgram = false) {
  // A program stores its messages without a gap: `the router.internal error`.
  const text = content.toString('latin1')
  refuse(name, text, text.replaceAll('internal error', ' '), isProgram)
}

/** Checks a packed file for the folders and names of the machine that built it. */
export function machine(name, content, traces) {
  if (traces.some(trace => trace && trace.length > 4 && content.includes(trace))) {
    throw new Error(`${name} shows the machine that built it`)
  }
}

/** Checks text that people read: the formula, the notes and a title. */
export function text(name, content) {
  refuse(name, content, content)
  const lower = content.toLowerCase()
  for (const start of lower.matchAll(/putio-|putdotio\//g)) {
    const from = start[0].endsWith('/') ? start.index + start[0].length : start.index
    const repository = lower.slice(from).match(/^[\p{Alphabetic}\p{N}_.-]*/u)[0]
    if (!PUBLIC_REPOSITORIES.includes(repository.replace(/\.+$/, ''))) {
      throw new Error(`${name} has the name of a private repository`)
    }
  }
}

/** Checks one title, which also has no link and names no person. */
export function title(content) {
  // `<`, `&` and `[` start a tag, a hidden letter and a link.
  if (content === '' || /:\/\/|www\./i.test(content) || /[<>&[\]@\p{Cc}]/u.test(content)) {
    throw new Error('it is empty or has a link, a mention, an address or HTML')
  }
  text('it', content)
}

function refuse(name, content, hosts, isProgram = false) {
  if (HOMES.some(home => content.includes(home))) throw new Error(`${name} has a home folder`)
  for (const { 0: word, index } of hosts.matchAll(WORDS)) {
    if (isPrivateHost(word)) throw new Error(`${name} has a private host: ${word}`)
    const isToken = PREFIXED_TOKEN.test(word) || isWebToken(word) ||
      hasCapitals(word) && !(isProgram && isUnicodeTable(hosts, index))
    // The message never shows it.
    if (isToken) throw new Error(`${name} has a token`)
  }
}

function isPrivateHost(word) {
  const host = word.toLowerCase().replace(/^\.+|\.+$/g, '')
  return LONG_PRIVATE_HOSTS.some(end => host.indexOf(end) > 0) ||
    PRIVATE_HOSTS.some(end => host.endsWith(end)) ||
    isPrivateAddress(host) ||
    host.endsWith('.put.io') && !PUBLIC_HOSTS.includes(host)
}

function isPrivateAddress(host) {
  if (!/^\d+(?:\.\d+){3}$/.test(host)) return false
  const parts = host.split('.').map(Number)
  if (parts.some(part => part > 255)) return false
  const [first, second] = parts
  return first === 10 || first === 192 && second === 168 ||
    first === 172 && second >= 16 && second < 32 ||
    first === 100 && second >= 64 && second < 128
}

function isWebToken(word) {
  const at = word.indexOf('eyJ')
  return at >= 0 && word.slice(at).split('.').length === 3
}

const hasCapitals = word =>
  (word.match(CAPITALS) ?? []).some(run => /\d/.test(run) && /[A-Z]/.test(run))

/** Only a whole table between two NULs, equal byte for byte, explains a match. */
function isUnicodeTable(content, at) {
  const from = content.lastIndexOf('\0', at) + 1
  const to = content.indexOf('\0', at)
  const hash = UNICODE_TABLES.get(to - from)
  return from > 0 && hash !== undefined &&
    createHash('sha256').update(content.slice(from, to), 'latin1').digest('hex') === hash
}
