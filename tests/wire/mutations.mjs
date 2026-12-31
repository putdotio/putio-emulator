// Compile each defect separately. A compile failure or unrelated server error fails this check.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { run } from './program.mjs'
import { scenarios } from './scenarios.mjs'

const source = new URL('../../app/', import.meta.url)
const cwd = mkdtempSync(join(tmpdir(), 'putilator-mutations-'))
const scenario = scenarios['an interrupted upload goes on from the last byte that arrived']
const defects = [
  ['the offset after an interruption',
    'reply.headers.insert("upload-offset", "${done.offset}")\n    reply.headers.insert("upload-length"',
    'reply.headers.insert("upload-offset", "0")\n    reply.headers.insert("upload-length"'],
  ['one file with all bytes',
    '.File(add_file(mut w.files, move file))',
    'let _ = add_file(mut w.files, file.clone())\n    .File(add_file(mut w.files, move file))'],
  ['the first wrong byte of the download',
    'let file = uploaded_file(handoff.name, parent, c.now, move bytes, c.micros)',
    `if bytes.len() > 5242882 { bytes.set(5242882, 255u8 - bytes.byte(5242882)) }
    let file = uploaded_file(handoff.name, parent, c.now, move bytes, c.micros)`],
]
try {
  for (const name of readdirSync(source)) {
    if (name.endsWith('.blood') || name === 'package.lock') {
      copyFileSync(new URL(name, source), join(cwd, name))
    }
  }
  const path = join(cwd, 'upload_http.blood')
  const original = readFileSync(path, 'utf8')
  const exe = join(cwd, 'putilator')
  const check = async (text) => {
    writeFileSync(path, text)
    execFileSync(process.env.BLOOD || 'blood',
      ['build', 'putilator.main', '--release', '--offline', '--frozen', '-o', exe],
      { cwd, stdio: 'inherit' })
    await run([exe], scenario)
  }
  await check(original)
  for (const [message, before, after] of defects) {
    assert.equal(original.split(before).length, 2, `expected one mutation site for ${message}`)
    await assert.rejects(check(original.replace(before, after)), (error) =>
      error.code === 'ERR_ASSERTION' && error.message.startsWith(message) &&
      (message !== 'the first wrong byte of the download' || error.actual === 5242882))
    console.log(`caught: ${message}`)
  }
  await check(original)
  console.log('clean build passed before and after mutations')
} finally {
  rmSync(cwd, { recursive: true, force: true })
}
