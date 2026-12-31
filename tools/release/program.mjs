// Checks that a program runs on its system without anything else.
import { isLinux } from './system.mjs'

const SYMBOLS = ['.symtab\0', '.debug_info\0', '_ZN4core', '_RNv']
const SYSTEM_LIBRARIES = ['/ld-linux', '/ld-musl', 'libc.so.']

/** Whether `size` bytes at `at` are inside `length` bytes. */
const fits = (length, at, size) => at <= length && size <= length - at

export function checkProgram(system, name, content) {
  const refuse = why => { throw new Error(`${name} ${why}`) }
  if (isLinux(system)) checkElf(system, content, refuse)
  else checkMachO(content, refuse)
  if (SYMBOLS.some(symbol => content.includes(symbol))) refuse('has symbols')
  if (isLinux(system) && SYSTEM_LIBRARIES.some(part => content.includes(part))) {
    refuse('needs a system library')
  }
}

function checkElf(system, d, refuse) {
  const u64 = at => Number(d.readBigUInt64LE(at))
  if (d.length < 64 || d.toString('latin1', 0, 4) !== '\x7fELF') refuse('is not an ELF program')
  // 64 bits, little endian, version 1, for System V or Linux.
  if (d[4] !== 2 || d[5] !== 1 || d[6] !== 1 || d[7] !== 0 && d[7] !== 3) {
    refuse('is not a 64-bit Linux program')
  }
  const kind = d.readUInt16LE(16)
  if (d.readUInt16LE(18) !== system.machine) refuse('is for another machine')
  if (kind !== 2 && kind !== 3) refuse('is not a program')
  if (u64(24) === 0) refuse('has no start')

  const table = u64(32)
  const count = d.readUInt16LE(56)
  if (count === 0 || d.readUInt16LE(54) !== 56 || !fits(d.length, table, count * 56)) {
    refuse('has a broken program table')
  }
  let loads = 0
  let dynamics = 0
  for (let at = table; at < table + count * 56; at += 56) {
    const segment = d.readUInt32LE(at)
    if (segment === 3) refuse('needs a system library: it has a loader')
    if (segment !== 1 && segment !== 2) continue
    const [offset, size] = [u64(at + 8), u64(at + 32)]
    if (!fits(d.length, offset, size)) refuse('has a segment outside the file')
    if (segment === 1) loads += 1
    else {
      dynamics += 1
      checkDynamic(d.subarray(offset, offset + size), kind === 3, refuse)
    }
  }
  if (loads === 0) refuse('loads nothing')
  if (dynamics > 1 || kind === 3 && dynamics === 0) refuse('has a broken program table')

  const sections = u64(40)
  const sectionCount = d.readUInt16LE(60)
  if (sections === 0 && sectionCount === 0) return
  if (sectionCount === 0 || d.readUInt16LE(58) !== 64 ||
    !fits(d.length, sections, sectionCount * 64)) {
    refuse('has a broken section table')
  }
  for (let i = 0; i < sectionCount; i += 1) {
    if (d.readUInt32LE(sections + i * 64 + 4) === 2) refuse('has symbols')
  }
}

function checkDynamic(d, isPie, refuse) {
  let isProgram = false
  for (let at = 0; fits(d.length, at, 16); at += 16) {
    const tag = d.readBigUInt64LE(at)
    if (tag === 0n) {
      if (isPie && !isProgram) refuse('is a library')
      return
    }
    if (tag === 1n) refuse('needs a system library: it has NEEDED')
    if (tag === 15n || tag === 29n) refuse('has a path to libraries')
    // DT_FLAGS_1 with DF_1_PIE tells a program from a library.
    if (tag === 0x6ffffffbn && d.readBigUInt64LE(at + 8) & 0x08000000n) isProgram = true
  }
  refuse('has a dynamic table without an end')
}

function checkMachO(d, refuse) {
  if (d.length < 32 || d.readUInt32LE(0) !== 0xfeedfacf) refuse('is not a 64-bit Mac program')
  if (d.readUInt32LE(4) !== 0x0100000c) refuse('is for another machine')
  if (d.readUInt32LE(12) !== 2) refuse('is not a program')
  const count = d.readUInt32LE(16)
  const end = 32 + d.readUInt32LE(20)
  if (count === 0 || end > d.length) refuse('has a broken load table')
  let at = 32
  let isSigned = false
  let versions = 0
  for (let i = 0; i < count; i += 1) {
    const size = fits(end, at, 8) ? d.readUInt32LE(at + 4) : 0
    if (size < 8 || !fits(end, at, size)) refuse('has a broken load table')
    const command = d.subarray(at, at + size)
    // Bit 31 only tells the loader that it has to know the command.
    const kind = command.readUInt32LE(0) & 0x7fffffff
    if (kind === 0x32) {
      if (size < 24 || command.readUInt32LE(8) !== 1 || command.readUInt32LE(12) !== 0x001a0000) {
        refuse('must target macOS 26.0')
      }
      versions++
    }
    if (kind === 0x1c) refuse('has a path to libraries')
    // Every way to load a library: plain, weak, again, lazy and upward.
    if ([0x0c, 0x18, 0x1f, 0x20, 0x23].includes(kind)) {
      const from = size < 24 ? size : command.readUInt32LE(8)
      const library = command.toString('latin1', from).split('\0')[0]
      if (!/^\/(?:usr\/lib|System\/Library)\/(?!.*\.\.)/.test(library)) {
        refuse('needs a library that Macs do not have')
      }
    }
    if (kind === 0x1d) {
      isSigned = size >= 16 && command.readUInt32LE(12) > 0 &&
        fits(d.length, command.readUInt32LE(8), command.readUInt32LE(12))
    }
    at += size
  }
  // A Mac with Apple silicon starts no program without a signature.
  if (!isSigned) refuse('has no signature')
  if (versions !== 1) refuse('must declare one macOS version')
}
