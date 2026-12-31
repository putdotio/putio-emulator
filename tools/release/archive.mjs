// Packs an archive and checks one. Only plain ustar in plain gzip passes, so no extra
// record can hide a name.
import { existsSync, lstatSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { crc32, gzipSync, inflateRawSync } from 'node:zlib'

import { libraries } from './licenses.mjs'
import { checkProgram } from './program.mjs'
import { bytes, machine } from './scan.mjs'
import { ALIAS, LIBRARIES, LICENSE, PROGRAM, archiveOf, folderOf } from './system.mjs'

const BLOCK = 512
const MAX_TAR = 256 * 1024 * 1024
const REGULAR = '0'
const SYMLINK = '2'
const FOLDER = '5'

/** What an archive holds, in this order. The program answers to its old name too. */
const contents = (folder, program, license, texts) => [
  { path: `${folder}/`, kind: FOLDER, mode: 0o755 },
  { path: `${folder}/${LIBRARIES}`, kind: REGULAR, mode: 0o644, content: texts },
  { path: `${folder}/${LICENSE}`, kind: REGULAR, mode: 0o644, content: license },
  { path: `${folder}/${ALIAS}`, kind: SYMLINK, mode: 0o777, link: PROGRAM },
  { path: `${folder}/${PROGRAM}`, kind: REGULAR, mode: 0o755, content: program },
]

/** Packs a program that is built already. Nothing of this machine gets into the archive. */
export function pack(root, system, version, program, folder, traces = []) {
  const name = archiveOf(system, version)
  const file = join(folder, name)
  if (existsSync(file)) throw new Error(`${file} exists already`)
  if (!lstatSync(program).isFile()) throw new Error(`${program} is not a file`)
  const members = contents(
    folderOf(system, version),
    readFileSync(program),
    readFileSync(join(root, LICENSE)),
    Buffer.from(libraries(root, system)),
  )
  const archive = gzipSync(writeTar(members), { level: 9 })
  checkArchive(root, system, version, archive, traces)
  mkdirSync(folder, { recursive: true })
  // Only a checked archive gets its name.
  const part = join(folder, `.${name}.${process.pid}`)
  writeFileSync(part, archive, { flag: 'wx' })
  renameSync(part, file)
  return file
}

/** Checks the archive in the folder and returns the content of its files by name. */
export function openArchive(root, system, version, folder) {
  const name = archiveOf(system, version)
  try {
    return checkArchive(root, system, version, readFileSync(join(folder, name)))
  } catch (cause) {
    throw new Error(`${name}: ${cause.message}`, { cause })
  }
}

export function checkArchive(root, system, version, archive, traces = []) {
  const folder = folderOf(system, version)
  const members = readTar(gunzip(archive))
  const expected = contents(folder)
  for (const { path, kind, mode, link = '' } of expected) {
    const found = members.filter(member => member.path === path)
    if (found.length !== 1) {
      throw new Error(`the archive ${found.length === 0 ? 'misses' : 'repeats'} ${path}`)
    }
    if (found[0].kind !== kind || found[0].link !== link) {
      throw new Error(`${path} has another kind or target`)
    }
    // The system decides the mode of a link.
    if (kind !== SYMLINK && found[0].mode !== mode) {
      throw new Error(`${path} has other permissions`)
    }
  }
  if (members.length !== expected.length) throw new Error('the archive holds something else')

  const files = {}
  for (const { path, kind, content } of members) {
    if (kind !== REGULAR) continue
    const name = path.slice(folder.length + 1)
    bytes(name, content, name === PROGRAM)
    machine(name, content, traces)
    files[name] = content
  }
  checkProgram(system, PROGRAM, files[PROGRAM])
  if (!files[LICENSE].equals(readFileSync(join(root, LICENSE)))) {
    throw new Error('the archive has another license')
  }
  if (!files[LIBRARIES].equals(Buffer.from(libraries(root, system)))) {
    throw new Error('the archive misses the license of a library')
  }
  return files
}

function gunzip(archive) {
  // A flag in the header adds a name, a comment or another field.
  if (archive.length < 18 || archive.readUInt32BE(0) !== 0x1f8b0800) {
    throw new Error('the archive is not plain gzip')
  }
  let opened
  try {
    opened = inflateRawSync(archive.subarray(10), { info: true, maxOutputLength: MAX_TAR })
  } catch (cause) {
    throw new Error('the archive cannot be opened', { cause })
  }
  const tar = opened.buffer
  const end = 10 + opened.engine.bytesWritten
  if (archive.length !== end + 8) throw new Error('the archive has something after its end')
  if (archive.readUInt32LE(end) !== crc32(tar) || archive.readUInt32LE(end + 4) !== tar.length) {
    throw new Error('the archive cannot be opened')
  }
  return tar
}

const isZero = data => data.every(byte => byte === 0)

function checksum(header) {
  return header.reduce((sum, byte, i) => sum + (i >= 148 && i < 156 ? 32 : byte), 0)
}

/** The text of a field up to its first NUL. Only NUL may follow. */
function field(header, from, size) {
  const [text, ...rest] = header.toString('latin1', from, from + size).split('\0')
  if (rest.some(Boolean)) throw new Error('the archive has a broken header')
  return text
}

function octal(header, from, size) {
  const digits = header.toString('latin1', from, from + size).match(/^[ \0]*([0-7]+)[ \0]*$/)?.[1]
  if (!digits) throw new Error('the archive has a broken number')
  return Number.parseInt(digits, 8)
}

export function readTar(tar) {
  const members = []
  let at = 0
  while (at + BLOCK <= tar.length && !isZero(tar.subarray(at, at + BLOCK))) {
    const header = tar.subarray(at, at + BLOCK)
    if (octal(header, 148, 8) !== checksum(header)) {
      throw new Error('the archive has a wrong checksum')
    }
    if (header.toString('latin1', 257, 265) !== 'ustar\x0000') {
      throw new Error('the archive is not plain ustar')
    }
    bytes('a header of the archive', header)
    const path = field(header, 0, 100)
    if (!isZero(header.subarray(345))) throw new Error('the archive has a long name')
    const isRoot = octal(header, 108, 8) === 0 && octal(header, 116, 8) === 0 &&
      field(header, 265, 32) === 'root' && field(header, 297, 32) === 'root'
    if (!isRoot) throw new Error(`${path} names the user who packed it`)
    const kind = String.fromCharCode(header[156])
    const size = octal(header, 124, 12)
    if (kind !== REGULAR && size !== 0) throw new Error(`${path} is not a file and has content`)
    const from = at + BLOCK
    const end = from + Math.ceil(size / BLOCK) * BLOCK
    if (end > tar.length) throw new Error(`${path} is cut`)
    if (!isZero(tar.subarray(from + size, end))) {
      throw new Error(`${path} has something after its end`)
    }
    members.push({
      path,
      kind,
      link: field(header, 157, 100),
      mode: octal(header, 100, 8),
      content: tar.subarray(from, from + size),
    })
    at = end
  }
  if (at + 2 * BLOCK > tar.length || !isZero(tar.subarray(at))) {
    throw new Error('the archive has no clean end')
  }
  return members
}

export function writeTar(members) {
  const blocks = members.flatMap(({ path, kind, mode, link = '', content = Buffer.alloc(0) }) => {
    if (path.length > 100 || link.length > 100) throw new Error(`${path} is too long`)
    const header = Buffer.alloc(BLOCK)
    const number = (value, at, size) =>
      header.write(value.toString(8).padStart(size - 1, '0'), at, 'latin1')
    header.write(path, 0, 'latin1')
    number(mode, 100, 8)
    number(0, 108, 8)
    number(0, 116, 8)
    number(content.length, 124, 12)
    number(0, 136, 12)
    header.write(kind, 156, 'latin1')
    header.write(link, 157, 'latin1')
    header.write('ustar\x0000root', 257, 'latin1')
    header.write('root', 297, 'latin1')
    number(0, 329, 8)
    number(0, 337, 8)
    number(checksum(header), 148, 8)
    return [header, content, Buffer.alloc((BLOCK - content.length % BLOCK) % BLOCK)]
  })
  return Buffer.concat([...blocks, Buffer.alloc(2 * BLOCK)])
}
