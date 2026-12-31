import assert from 'node:assert/strict'
import { existsSync, lstatSync, readFileSync, readdirSync, readlinkSync, symlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'
import { gunzipSync, gzipSync } from 'node:zlib'

import { checkArchive, openArchive, pack, readTar, writeTar } from './archive.mjs'
import { FINE, REPOSITORY, checkout, elf, machO, program, temporary } from './fixture.mjs'
import { LINUX_ARM, LINUX_X64, MAC, SYSTEMS, output } from './system.mjs'

const VERSION = '0.0.1'
const NAME = `putemu-${VERSION}-linux-x64`

function packed(t, system, content = program(system), traces = []) {
  const root = checkout(t)
  const built = join(root, 'built')
  writeFileSync(built, content)
  return { root, file: pack(root, system, VERSION, built, join(root, 'out'), traces) }
}

/** Says why the check refuses an archive after this change of its members. */
function refused(t, change, compress = gzipSync, system = LINUX_X64) {
  const { root, file } = packed(t, system)
  const members = readTar(gunzipSync(readFileSync(file)))
  const changed = change(members) ?? members
  const archive = compress(writeTar(changed))
  return assert.throws.bind(assert, () => checkArchive(root, system, VERSION, archive))
}

const find = (members, name) => members.find(({ path }) => path.endsWith(`/${name}`))
const cut = (member, part) => {
  const text = member.content.toString()
  assert.ok(text.includes(part), part)
  member.content = Buffer.from(text.replace(part, ''))
}

test('release::scan::stops_an_archive_that_shows_or_misses_something', t => {
  for (const system of SYSTEMS) packed(t, system)
  for (const [text, expected] of [
    ['at /home/robin/putemu/src/main.rs', /a home folder/],
    ['x\0/Users/robin/.cargo\0', /a home folder/],
    ['/srv/_work/putemu/src/main.rs', /a home folder/],
    ['http://build.example.internal/', /a private host/],
    ['connect to 192.168.1.20:80', /a private host/],
    ['https://secret.put.io', /a private host/],
    ['ghp_abcdefghijklmnopqrstuvwxyz0123456789', /a token/],
    ['token=ABCDEFGHIJ0123456789&x', /a token/],
    ['build.example.internalfailed', /a private host/],
    ['closedABCDEFGHIJ0123456789failed', /a token/],
    ['xeyJhbGciOi.eyJzdWIi.c2lnbmF0dXJl', /a token/],
    ['\0__RNvCs1234_4core\0', /symbols/],
    ['\0.symtab\0.strtab\0', /symbols/],
    ['/lib64/ld-linux-x86-64.so.2', /a system library/],
  ]) {
    assert.throws(() => packed(t, LINUX_X64, program(LINUX_X64, text)), expected, text)
  }
  for (const part of ['- libgcc\n', '- musl\n']) {
    refused(t, members => cut(find(members, 'LIBRARY-LICENSES.txt'), part))(/the license of a library/)
  }
  refused(t, members => cut(find(members, 'LICENSE'), 'MIT License'))(/another license/)
  refused(t, members => [...members, { ...find(members, 'LICENSE'), path: `${NAME}/notes.txt` }])(/holds/)
})

test('release::gate::the_program_has_the_license_of_the_repository', t => {
  const { root } = packed(t, LINUX_X64)
  const files = openArchive(root, LINUX_X64, VERSION, join(root, 'out'))
  assert.ok(files.LICENSE.equals(readFileSync(join(REPOSITORY, 'LICENSE'))))
})

test('other programs open the archive, and putemu is putilator', t => {
  for (const system of SYSTEMS) {
    const { root, file } = packed(t, system)
    const name = `putemu-${VERSION}-${system.name}`
    assert.equal(file, join(root, 'out', `${name}.tar.gz`))
    assert.deepEqual(output('tar', ['-tzf', file], root).trim().split('\n').sort(), [
      `${name}/`, `${name}/LIBRARY-LICENSES.txt`, `${name}/LICENSE`, `${name}/putemu`, `${name}/putilator`,
    ])
    const open = temporary(t)
    output('tar', ['-xzf', file], open)
    assert.equal(readlinkSync(join(open, name, 'putemu')), 'putilator')
    assert.ok(readFileSync(join(open, name, 'putemu')).equals(program(system)))
    assert.equal(lstatSync(join(open, name, 'putilator')).mode & 0o777, 0o755)
  }
})

test('two packs are equal, and a pack never replaces or leaves an archive', t => {
  const { root, file } = packed(t, MAC)
  assert.ok(readFileSync(file).equals(readFileSync(packed(t, MAC).file)))
  assert.throws(() => pack(root, MAC, VERSION, join(root, 'built'), join(root, 'out')), /exists already/)
  symlinkSync('built', join(root, 'link'))
  assert.throws(() => pack(root, MAC, VERSION, join(root, 'link'), join(root, 'other')), /is not a file/)
  assert.throws(() => pack(root, MAC, VERSION, join(root, 'built'), join(root, 'other'), ['127.0.0.1']), /shows the machine/)
  assert.ok(!existsSync(join(root, 'other')))
  assert.deepEqual(readdirSync(join(root, 'out')), [`putemu-${VERSION}-macos-arm64.tar.gz`])
})

test('stops a member that is missing, repeated or of another kind, target, owner or mode', t => {
  const change = (name, values) => members => { Object.assign(find(members, name), values) }
  refused(t, members => members.filter(({ path }) => !path.endsWith('/putemu')))(/misses/)
  refused(t, members => [...members, find(members, 'putemu')])(/repeats/)
  refused(t, change('putemu', { link: '/bin/sh' }))(/another kind or target/)
  refused(t, change('putemu', { kind: '0', link: '' }))(/another kind or target/)
  refused(t, change('putilator', { mode: 0o644 }))(/other permissions/)
  refused(t, change('LICENSE', { mode: 0o4644 }))(/other permissions/)
  const { root, file } = packed(t, LINUX_X64)
  const tar = gunzipSync(readFileSync(file))
  const header = (at, text) => {
    const changed = Buffer.from(tar)
    changed.write(text, at, 'latin1')
    let sum = 0
    for (let i = 0; i < 512; i += 1) sum += i >= 148 && i < 156 ? 32 : changed[i]
    changed.write(sum.toString(8).padStart(7, '0'), 148, 'latin1')
    return () => checkArchive(root, LINUX_X64, VERSION, gzipSync(changed))
  }
  assert.throws(header(265, 'robin\0'), /names the user/)
  assert.throws(header(108, '0001750'), /names the user/)
  assert.throws(header(345, 'long'), /a long name/)
  assert.throws(header(257, 'ustar  \0'), /not plain ustar/)
})

test('stops a broken archive or one that hides something', t => {
  const { root, file } = packed(t, LINUX_X64)
  const archive = readFileSync(file)
  const tar = gunzipSync(archive)
  const check = content => () => checkArchive(root, LINUX_X64, VERSION, content)
  check(archive)()
  const named = Buffer.from(archive)
  named[3] = 8
  const corrupt = Buffer.from(archive)
  corrupt[corrupt.length - 8] ^= 1
  const wrong = Buffer.from(tar)
  wrong[148] ^= 1
  for (const [content, expected] of [
    [Buffer.from('x'), /not plain gzip/],
    [named, /not plain gzip/],
    [archive.subarray(0, 100), /cannot be opened/],
    [corrupt, /cannot be opened/],
    [Buffer.concat([archive, Buffer.from('more')]), /something after its end/],
    [Buffer.concat([archive, gzipSync('more')]), /something after its end/],
    [gzipSync(wrong), /checksum|broken number/],
    [gzipSync(tar.subarray(0, -1024)), /no clean end/],
    [gzipSync(Buffer.concat([tar, Buffer.from('more')])), /no clean end/],
  ]) {
    assert.throws(check(content), expected)
  }
})

test('each system takes only its own programs', t => {
  for (const system of SYSTEMS) {
    for (const other of SYSTEMS.filter(other => other !== system)) {
      assert.throws(() => packed(t, system, program(other)), /another machine|is not a/, `${other.name} for ${system.name}`)
    }
  }
})

test('stops a Linux program that is not static', t => {
  const PIE = [[0x6ffffffb, 0x08000000], [0, 0]]
  packed(t, LINUX_ARM, elf(LINUX_ARM, { kind: 3, segments: [1, 2], dynamic: PIE }))
  for (const [shape, expected] of [
    [{ segments: [1, 3] }, /a loader/],
    [{ segments: [1, 2], dynamic: [[1, 5], [0, 0]] }, /NEEDED/],
    [{ segments: [1, 2], dynamic: [[29, 5], [0, 0]] }, /a path to libraries/],
    [{ segments: [1, 2], dynamic: [[5, 5]] }, /without an end/],
    [{ kind: 3, segments: [1, 2], dynamic: [[0, 0]] }, /is a library/],
    [{ kind: 3 }, /broken program table/],
    [{ kind: 1 }, /is not a program/],
    [{ segments: [] }, /broken program table/],
    [{ segments: [6] }, /loads nothing/],
    [{ section: 2 }, /has symbols/],
  ]) {
    assert.throws(() => packed(t, LINUX_X64, elf(LINUX_X64, shape)), expected, JSON.stringify(shape))
  }
  packed(t, LINUX_X64, elf(LINUX_X64, { section: 1 }))
})

test('stops a Mac program that does not start on another Mac', t => {
  const rpath = Buffer.alloc(16)
  rpath.writeUInt32LE(0x8000001c, 0)
  rpath.writeUInt32LE(16, 4)
  const endless = Buffer.alloc(8)
  packed(t, MAC, machO({ libraries: ['/usr/lib/libSystem.B.dylib', '/System/Library/Frameworks/Security.framework/Security'] }))
  for (const [shape, expected] of [
    [{ libraries: ['/opt/homebrew/lib/libx.dylib'] }, /a library that Macs do not have/],
    [{ libraries: ['@rpath/libx.dylib'] }, /a library that Macs do not have/],
    [{ libraries: ['/usr/lib/../../opt/libx.dylib'] }, /a library that Macs do not have/],
    [{ commands: [rpath] }, /a path to libraries/],
    [{ commands: [endless] }, /a broken load table/],
    [{ isSigned: false }, /no signature/],
    [{ minimum: 0x000f0000 }, /target macOS 26/],
    [{ minimum: 0x001a0001 }, /target macOS 26/],
    [{ cpu: 0x01000007 }, /another machine/],
    [{ kind: 6 }, /is not a program/],
    [{ text: `${FINE}\0__RNvCs1234_4core` }, /symbols/],
  ]) {
    assert.throws(() => packed(t, MAC, machO(shape)), expected, JSON.stringify(shape))
  }
})

test('a cut program is refused and does not break the check', t => {
  for (const [system, content] of [[LINUX_X64, elf(LINUX_X64)], [MAC, machO()]]) {
    for (let size = 0; size < content.length - FINE.length - 2; size += 1) {
      assert.throws(() => packed(t, system, content.subarray(0, size)), /^Error: putilator /, `${system.name} ${size}`)
    }
  }
})
