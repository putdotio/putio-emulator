import assert from 'node:assert/strict'
import { test } from 'node:test'

import { bytes, machine, text } from './scan.mjs'

test('release::scan::stops_a_file_that_shows_its_machine', () => {
  const traces = ['/srv/build', 'robins-mac', '', undefined, 'abcd']
  machine('x', Buffer.from('putemu/src/main.rs abcd'), traces)
  assert.throws(() => machine('x', Buffer.from('\0/srv/build/src/main.rs'), traces), /shows the machine/)
  assert.throws(() => machine('x', Buffer.from('built on robins-mac'), traces), /shows the machine/)
})

test('release::scan::stops_text_that_names_a_private_repository_or_host', () => {
  text('x', 'Play a video with putio-cli or #tags')
  text('x', 'See putdotio/putio-emulator')
  text('x', 'See putdotio/putio-emulator.')
  for (const bad of [
    'Read from build.example.internal error pages',
    'see putdotio/putio-secret',
    'Play a video in putio-secret',
    'Play a video in putio-cli-something',
    'Play a video in PUTIO-SECRET',
  ]) {
    assert.throws(() => text('x', bad), /private/, bad)
  }
})

test('passes what only looks private', () => {
  for (const fine of [
    '10.0.0', '172.32.0.1', '100.128.0.1', '192.169.1.1', '10.0.0.256', '.internal', 'a.local.example',
    'app.put.io', 'ghp_short', 'eyJ.one', 'ABCDEFGHIJKLMNOPQRST', '01234567890123456789',
    'ABCDEFGHIJ01234567890',
  ]) {
    bytes('x', Buffer.from(fine))
  }
  for (const bad of ['10.0.0.1', '172.16.0.1', '172.31.9.9', '100.64.0.1', 'nas.lan', 'x.ts.net', '.nas.local.']) {
    assert.throws(() => bytes('x', Buffer.from(`at ${bad} now`)), /a private host/, bad)
  }
})

test('never shows a token and never excuses one by its place alone', () => {
  const token = Array.from({ length: 10 }, (_, i) => String.fromCharCode(65 + i)).join('') + '0123456789'
  const table = Buffer.from(`\0${token.padEnd(1853, ' ')}\0`)
  for (const isProgram of [false, true]) {
    assert.throws(() => bytes('x', table, isProgram), error => {
      assert.equal(error.message, 'x has a token')
      return true
    })
  }
})
