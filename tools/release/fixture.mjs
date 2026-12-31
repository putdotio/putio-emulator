// Made-up checkouts and programs for the tests.
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'

import { LICENSE, isLinux } from './system.mjs'

export const REPOSITORY = resolve(import.meta.dirname, '../..')
export const FINE = 'Putio-Client-IP putio-file-id on the router.internal error http://127.0.0.1:7888 http://api.put.io/v2/docs'

export function temporary(t) {
  const folder = mkdtempSync(join(tmpdir(), 'putilator-release-'))
  t.after(() => rmSync(folder, { recursive: true, force: true }))
  return folder
}

export function write(root, file, content) {
  mkdirSync(dirname(join(root, file)), { recursive: true })
  writeFileSync(join(root, file), content)
}

/** A checkout with only what a release reads, besides npm/. */
export function checkout(t) {
  const root = temporary(t)
  copyFileSync(join(REPOSITORY, LICENSE), join(root, LICENSE))
  write(root, 'app/package.blood', 'Package {\n    name: "putilator"\n    toolchain: "0.0.28"\n}\n')
  write(root, 'app/package.lock', `Lock {
  deps: [
    LockedDep {
      name: "http"
      url: "https://github.com/anomalyco/blood.git"
    }
  ]
}
`)
  return root
}

/** The smallest program that a check takes for this system, with this text inside. */
export function program(system, text = FINE) {
  return isLinux(system) ? elf(system, { text }) : machO({ text })
}

export function elf(system, { text = FINE, kind = 2, segments = [1], dynamic = [], section } = {}) {
  const table = Buffer.alloc(64 + segments.length * 56)
  table.write('\x7fELF\x02\x01\x01', 'latin1')
  table.writeUInt16LE(kind, 16)
  table.writeUInt16LE(system.machine, 18)
  table.writeBigUInt64LE(0x400000n, 24)
  table.writeBigUInt64LE(64n, 32)
  table.writeUInt16LE(56, 54)
  table.writeUInt16LE(segments.length, 56)
  const entries = Buffer.alloc(dynamic.length * 16)
  dynamic.flat().forEach((value, i) => entries.writeBigUInt64LE(BigInt(value), i * 8))
  segments.forEach((segment, i) => {
    const at = 64 + i * 56
    table.writeUInt32LE(segment, at)
    if (segment === 2) table.writeBigUInt64LE(BigInt(table.length), at + 8)
    table.writeBigUInt64LE(BigInt(segment === 2 ? entries.length : 64), at + 32)
  })
  const body = [table, entries, Buffer.from(`\0${text}\0`, 'latin1')]
  if (section !== undefined) {
    const header = Buffer.alloc(64)
    header.writeUInt32LE(section, 4)
    table.writeBigUInt64LE(BigInt(Buffer.concat(body).length), 40)
    table.writeUInt16LE(64, 58)
    table.writeUInt16LE(1, 60)
    body.push(header)
  }
  return Buffer.concat(body)
}

export function machO({
  text = FINE, cpu = 0x0100000c, kind = 2, libraries = ['/usr/lib/libSystem.B.dylib'],
  isSigned = true, commands = [], minimum = 0x001a0000,
} = {}) {
  const loads = libraries.map(library => {
    const command = Buffer.alloc(24 + Math.ceil((library.length + 1) / 8) * 8)
    command.writeUInt32LE(0x0c, 0)
    command.writeUInt32LE(command.length, 4)
    command.writeUInt32LE(24, 8)
    command.write(library, 24, 'latin1')
    return command
  })
  const version = Buffer.alloc(24)
  version.writeUInt32LE(0x32, 0)
  version.writeUInt32LE(24, 4)
  version.writeUInt32LE(1, 8)
  version.writeUInt32LE(minimum, 12)
  version.writeUInt32LE(0x001a0000, 16)
  loads.push(version)
  const signature = Buffer.alloc(16)
  const all = Buffer.concat([...loads, ...commands, ...(isSigned ? [signature] : [])])
  const header = Buffer.alloc(32)
  header.writeUInt32LE(0xfeedfacf, 0)
  header.writeUInt32LE(cpu, 4)
  header.writeUInt32LE(kind, 12)
  header.writeUInt32LE(loads.length + commands.length + Number(isSigned), 16)
  header.writeUInt32LE(all.length, 20)
  if (isSigned) {
    all.writeUInt32LE(0x1d, all.length - 16)
    all.writeUInt32LE(16, all.length - 12)
    all.writeUInt32LE(32 + all.length, all.length - 8)
    all.writeUInt32LE(1, all.length - 4)
  }
  return Buffer.concat([header, all, Buffer.from(`\0${text}\0`, 'latin1')])
}
