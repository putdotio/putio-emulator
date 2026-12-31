import assert from 'node:assert/strict'
import { test } from 'node:test'

import { temporary, write } from './fixture.mjs'
import { FIRST_NOTES, after, change, next, notes, parseVersion } from './plan.mjs'
import { text } from './scan.mjs'
import { output } from './system.mjs'

test('release::plan::the_type_of_a_title_decides_the_version', () => {
  for (const [title, expected] of [
    ['feat: play a video (#4)', '0.3.0'],
    ['fix(auth): refuse an old code (#5)', '0.2.6'],
    ['feat!: rename a command', '0.3.0'],
    ['refactor(cli)!: rename a command', '0.3.0'],
    ['fix(deps): update rust crate axum to v1 (#6)', undefined],
    ['fix(deps)!: update rust crate axum to v1 (#6)', undefined],
    ['chore(deps): update rust crate axum', undefined],
    ['test: ask more (#7)', undefined],
    ['Merge a branch', undefined],
    ['fix(auth: refuse an old code', undefined],
    ['fix(auth) : refuse an old code', undefined],
  ]) {
    const found = change(title)
    assert.equal(found && after('0.2.5', found.kind), expected, title)
  }
  assert.equal(after('1.2.3', change('feat!: x').kind), '2.0.0')
  assert.deepEqual(parseVersion('0.12.0'), [0, 12, 0])
  for (const bad of ['1.2', '01.2.3', '1.2.3-rc.1', 'v1.2.3', '', '1.2.3\n', '1.2.3.4']) {
    assert.throws(() => parseVersion(bad), /is not a version/, bad)
  }
})

function notesOf(titles) {
  const changes = titles.map(change).filter(Boolean)
  assert.equal(changes.length, titles.length)
  const written = notes(changes)
  text('the notes', written)
  return written
}

test('release::plan::the_notes_hold_no_number_of_an_issue', () => {
  assert.equal(
    notesOf([
      'fix: keep (#1) here (#12)',
      'fix: show error #404 again',
      'fix: stop two crashes (#12, #13)',
      'fix: end a reply (fixes #12)',
      'fix: show the color #1a2b3c',
      'fix: read #tags in putio-cli',
      'feat: play a video (#4)',
    ]),
    '## New\n\n- Play a video\n\n## Fixed\n\n- Keep here\n- Show error again\n' +
      '- Stop two crashes\n- End a reply\n- Show the color #1a2b3c\n' +
      '- Read #tags in putio-cli\n',
  )
})

test('release::plan::a_title_that_is_not_fit_for_the_public_blocks_nothing', () => {
  for (const bad of [
    'fix: follow https://example.com/page',
    'fix: follow www.example.com',
    'fix: follow WWW.example.com',
    'fix: show a hint <a href="//example.com">here</a>',
    'fix: follow https&colon;//example.com',
    'fix: follow [this][1]',
    'fix: follow [this](page)',
    'fix: thank @robin',
    'fix: write to robin@example.com',
    'fix: play in putio-secret',
    'fix: play in putio-cli-something',
    'fix: play in putdotio/secret',
    'fix: ask secret.put.io',
    'fix: ask build.example.internal error pages',
    'fix: read /home/robin/file',
    'fix: (#12)',
    'fix: (#12, #13)',
  ]) {
    assert.equal(notesOf([bad]), 'Other changes\n', bad)
    assert.equal(notesOf([bad, 'feat: play a video']), '## New\n\n- Play a video\n', bad)
  }
})

test('release::plan::the_first_notes_are_fit_for_the_public', () => {
  text('the first notes', FIRST_NOTES)
  assert.deepEqual(next('/', undefined), { version: '0.1.0', notes: FIRST_NOTES })
})

function history(t) {
  const root = temporary(t)
  const git = (...args) => output('git', args, root).trim()
  git('init', '-q')
  const commit = (files, title) => {
    for (const file of files) write(root, file, title)
    git('add', '-A')
    git('-c', 'user.name=Robin', '-c', 'user.email=robin@example.com',
      '-c', 'commit.gpgsign=false', 'commit', '-qm', title)
    return git('rev-parse', 'HEAD')
  }
  return { root, git, commit }
}

test('release::plan::only_a_change_of_the_program_makes_a_release', t => {
  const { root, commit } = history(t)
  const last = { version: '0.1.0', commit: commit(['app/main.blood'], 'feat: start') }
  commit(['tools/compare/tool.blood'], 'feat: compare more')
  commit(['tools/embed/main.blood'], 'feat: generate embedded assets')
  commit(['tools/embed/unicode.blood'], 'build: pin the existing case tables')
  commit(['app/main.blood'], 'refactor: move code')
  commit(['app/files_tests.blood'], 'fix: ask more')
  commit(['app/package.lock'], 'fix: pin again')
  assert.equal(next(root, last), undefined)
  assert.deepEqual(next(root, last, true), { version: '0.1.1', notes: 'A rehearsal.\n' })
  commit(['app/main.blood'], 'fix: end a reply')
  assert.deepEqual(next(root, last), { version: '0.1.1', notes: '## Fixed\n\n- End a reply\n' })
  commit(['app/package.blood'], 'feat: ask @robin for a smaller program')
  assert.deepEqual(next(root, last), { version: '0.2.0', notes: '## Fixed\n\n- End a reply\n' })
  for (const unknown of ['0000000', '--all', '']) {
    assert.throws(() => next(root, { version: '0.1.0', commit: unknown }), /last release/)
  }
})

test('a filename casing fix in the embedded tables makes a patch release', t => {
  const { root, commit } = history(t)
  const last = { version: '1.0.0', commit: commit(['README.md'], 'docs: start') }
  commit(['tools/embed/unicode.blood'], 'fix: correct filename casing')
  assert.deepEqual(next(root, last), { version: '1.0.1', notes: '## Fixed\n\n- Correct filename casing\n' })
})

test('each part of the program makes a release', t => {
  const { root, commit } = history(t)
  let last = commit(['README.md'], 'docs: start')
  for (const file of ['app/api.blood', 'assets/icon.png', 'situations/one.json', 'tools/release/putemu.rb']) {
    const now = commit([file], 'fix: end a reply')
    assert.equal(next(root, { version: '1.0.0', commit: last })?.version, '1.0.1', file)
    last = now
  }
})

test('a release follows one from before the program moved', t => {
  const { root, git, commit } = history(t)
  const last = { version: '0.12.0', commit: commit(['crates/putemu/src/main.rs'], 'feat: start') }
  commit(['crates/putemu/src/main.rs'], 'fix: end a reply')
  git('rm', '-q', 'crates/putemu/src/main.rs')
  commit(['app/main.blood'], 'feat: answer to putilator')
  assert.deepEqual(next(root, last), {
    version: '0.13.0',
    notes: '## New\n\n- Answer to putilator\n\n## Fixed\n\n- End a reply\n',
  })
})
