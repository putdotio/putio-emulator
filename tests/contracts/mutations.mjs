// Compare the same named contract on clean and deliberately broken local programs.
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const defects = [
  ['fault', 'fault.retry_after.is_some() && fault.kind != "status"', 'fault.retry_after.is_some() && fault.kind == "status"',
    'faults::retry_after_needs_a_status_and_whole_seconds'],
  ['fault', 'fault.value < 400 || fault.value > 599', 'fault.value < 200 || fault.value > 599',
    'faults::a_wrong_fault_is_refused'],
  ['fault', 'fault.file.is_some() && !fault_has_file(operation)', 'fault.file.is_some() && fault_has_file(operation)',
    'faults::a_fault_names_only_what_a_request_can_name'],
  ['http', 'else { inclusive + 1 }', 'else { inclusive }',
    'faults::a_part_of_a_file_is_only_that_part'],
  ['auth', 'let _ = try w.auth.codes.remove(index)', 'let _ = index',
    'account::a_code_gives_its_token_once_also_when_the_reply_gets_lost'],
  ['sharing', 'link.id != id', 'link.id != id + 1',
    'links::a_link_stays_until_its_owner_revokes_it'],
  ['history', '"application/x-bittorrent"', '"application/octet-stream"',
    'uploads::same_named_torrents_keep_their_own_bytes_in_history'],
  ['socket', '255u8 - q.output.byte(index)', 'q.output.byte(index)',
    'faults::a_changed_byte_is_the_only_difference'],
  ['updates', '\\"websocket\\":false', '\\"websocket\\":true',
    'updates::says_that_there_is_no_web_socket'],
  ['request', '"it has more than 1048576 bytes"', '"unknown size"',
    'records::a_record_says_why_its_body_is_missing'],
]
const source = new URL('../../app/', import.meta.url)
const folder = mkdtempSync(join(tmpdir(), 'putilator-contracts-'))
const program = join(folder, 'putemu')
const suites = readdirSync(import.meta.dirname)
  .filter(file => file.endsWith('.test.mjs'))
  .map(file => join(import.meta.dirname, file))

function run(broken) {
  execFileSync(process.env.BLOOD || 'blood',
    ['build', 'putilator.main', '--release', '--offline', '--frozen', '-o', program],
    { cwd: folder, stdio: 'inherit' })
  const names = broken ? [broken] : defects.map(row => row[3])
  const { PUTEMU: _, ...env } = process.env
  const result = spawnSync(process.execPath,
    ['--test', '--test-reporter=tap', '--test-concurrency=1', `--test-name-pattern=^(${names.join('|')})$`, ...suites],
    { env: { ...env, PUTILATOR: program }, encoding: 'utf8', timeout: 60000 })
  if (result.error) throw result.error
  const output = result.stdout + result.stderr
  assert.equal(result.status, broken ? 1 : 0, output)
  for (const name of names) {
    assert.match(output, new RegExp(`^${broken ? 'not ' : ''}ok \\d+ - ${name}$`, 'm'), output)
  }
  if (broken) {
    assert.match(output, /ERR_ASSERTION/, output)
    assert.match(output, /^# fail 1$/m, output)
    console.log(`caught: ${broken}`)
  }
}

try {
  for (const file of readdirSync(source)) {
    if (file.endsWith('.blood') || file === 'package.lock') copyFileSync(new URL(file, source), join(folder, file))
  }
  run()
  for (const [area, before, after, name] of defects) {
    const file = join(folder, `${area}.blood`)
    const original = readFileSync(file, 'utf8')
    assert.equal(original.split(before).length, 2, `expected one mutation site for ${name}`)
    writeFileSync(file, original.replace(before, after))
    run(name)
    writeFileSync(file, original)
  }
  run()
  console.log('clean builds passed before and after mutations')
} finally {
  rmSync(folder, { recursive: true, force: true })
}
