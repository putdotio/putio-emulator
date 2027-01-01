// Makes the text of the replies of one side in the format of README.md, without a token, a user name, a port or
// a header that the comparison does not use.

import { crc32 } from 'node:zlib'

import { LOCAL } from './putemu.mjs'

/** What plain.blood and question.blood read. No other header gets into a file. */
const HEADERS = [
  'accept-ranges', 'access-control-allow-credentials', 'access-control-allow-headers',
  'access-control-allow-methods', 'access-control-allow-origin', 'access-control-expose-headers',
  'access-control-max-age', 'cache-control', 'content-disposition', 'content-range', 'content-type', 'location',
  'putio-file-id', 'tus-resumable', 'upload-length', 'upload-offset',
]
const HOST = '127.0.0.1:7888'

function isJson(text) {
  try {
    JSON.parse(text)
    return true
  } catch {
    return false
  }
}

/** The JSON text of a body. JSON stays as the server wrote it, because `1` and `1.0` differ. */
function bodyText({ headers, bytes }) {
  const type = headers['content-type'] ?? ''
  const text = bytes.toString()
  if (type.startsWith('application/json') && isJson(text)) return `{"json":${text}}`
  const isText = type.includes('mpegurl') || ['text/vtt', 'application/xspf', 'application/json'].some((one) => type.startsWith(one))
  if (isText && bytes.length > 0) return JSON.stringify({ text })
  return JSON.stringify({ bytes: { length: bytes.length, crc32: crc32(bytes), first_byte: bytes[0] ?? null } })
}

function questionText({ question, method, path, form, answer }) {
  const headers = Object.fromEntries(HEADERS.filter((name) => name in answer.headers).map((name) => [name, answer.headers[name]]))
  const start = JSON.stringify({ question, method, path, form, status: answer.status, headers })
  return `${start.slice(0, -1)},"body":${bodyText(answer)}}`
}

/** `role` is `live` for the side that stands in for put.io, or `putemu`. */
export function captureText(role, side, asked, operations = [], log = []) {
  const account = { token: `made-up-${role}-account`, download_token: `made-up-${role}-download`, username: `made-up-${role}-user` }
  const secrets = [[side.token, account.token], [side.downloadToken, account.download_token]]
  if (secrets.some(([secret]) => !/^[\w-]{8,}$/.test(secret)) || side.token === side.downloadToken) {
    throw new Error('a token of this account cannot be replaced safely')
  }
  // The longer one first, because it can hold the other.
  secrets.sort(([one], [other]) => other.length - one.length)
  // Only an emulator has a port of this run. One reply names it without `http://`.
  const hosts = LOCAL.test(side.base) ? [[side.base.replace('http://', ''), HOST]] : []
  const clean = (text) => [...hosts, ...secrets]
    .reduce((left, [from, to]) => left.replaceAll(from, to), text)
    // A user name can be an ordinary word, so only a whole text is one. A name of a field is not.
    .replace(new RegExp(`${JSON.stringify(side.username).replace(/[\\^$.*+?()[\]{}|]/g, '\\$&')}(?!\\s*:)`, 'g'), JSON.stringify(account.username))
  const names = [...side.names].map(([id, name]) => ({ id, name }))
  const parts = [
    '"format":"putemu-capture-1"', `"origin":"${side.wire.origin}"`, `"side":"${role}"`,
    `"account":${JSON.stringify({ ...account, root: side.root, names })}`,
    `"questions":[\n${asked.map((one) => clean(questionText(one))).join(',\n')}\n]`,
  ]
  if (role === 'putemu') {
    parts.push(`"operations":${JSON.stringify(operations)}`)
    const entries = log.map(({ method, path, unknown, unknown_options }) => ({ method, path, unknown, unknown_options }))
    parts.push(`"log":${clean(JSON.stringify(entries))}`)
  }
  const text = `{${parts.join(',\n')}}\n`
  if ([...hosts.filter(([host]) => host !== HOST), ...secrets].map(([secret]) => secret).some((secret) => text.includes(secret))) {
    throw new Error('the file still holds a token or an address of this account')
  }
  JSON.parse(text)
  return text
}
