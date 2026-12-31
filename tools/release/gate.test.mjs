// Rules that keep the bot key and the tap safe.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

import { REPOSITORY, temporary, write } from './fixture.mjs'
import { output } from './system.mjs'

const RELEASE = 'workflows/release.yml'
const KEY = 'private-key: ${{ secrets.PUTIO_CI_APP_PRIVATE_KEY }}\n'
const CONDITION = `    if: >-
      !cancelled() && github.ref == 'refs/heads/main' && vars.PUTEMU_RELEASES == 'on' &&
      needs.plan.result == 'success' &&
      (needs.install.result == 'success' || needs.plan.outputs.version == '' && needs.plan.outputs.formula == 'missing')
    runs-on: `
const TOKEN = `          owner: putdotio
          repositories: homebrew-tap
          permission-contents: write
      - name: `

const count = (text, part) => text.split(part).length - 1

function ours() {
  const folder = join(REPOSITORY, '.github')
  const names = readdirSync(folder, { recursive: true }).filter(name => /\.ya?ml$/.test(name))
  return new Map(names.map(name => [name, readFileSync(join(folder, name), 'utf8')]))
}

/** The text of the job that publishes, from its name to the next job. */
function publishJob(files) {
  const text = files.get(RELEASE) ?? ''
  const start = text.indexOf('\n  publish:\n')
  if (start < 0) throw new Error('no publish job')
  const [name, ...rest] = text.slice(start + 1).split(/(?<=\n)(?= {2}[^ \n#])/)
  assert.ok(name.startsWith('  publish:\n') && rest.every(Boolean))
  return name
}

function check(files) {
  const job = publishJob(files)
  if (count(job, KEY) !== 1) throw new Error('the publish job does not name the bot key once')
  const all = [...files.values()].reduce((sum, text) => sum + count(text.toLowerCase(), 'secrets'), 0)
  if (all !== 1) throw new Error('another place names a secret')
  if (!job.includes(CONDITION)) {
    throw new Error('the publish job does not run only on main and when it is on')
  }
  if (count(job, 'permission-') !== 1 || !job.includes(TOKEN)) {
    throw new Error('the token can do more than write the tap')
  }
}

test('release::gate::only_the_publishing_job_gets_the_bot_key', () => check(ours()))

test('release::gate::the_rule_for_the_bot_key_finds_each_fault', () => {
  const release = (from, to) => files => {
    const text = files.get(RELEASE)
    assert.ok(text.includes(from), from)
    files.set(RELEASE, text.replace(from, () => to))
  }
  const added = text => files => files.set('workflows/new.yml', text)
  for (const [expected, plant] of [
    ['another place', release('  build:\n', "  build:\n    env: { K: '${{ secrets.PUTIO_CI_APP_PRIVATE_KEY }}' }\n")],
    ['another place', added('env: { K: "${{ SECRETS[\'PUTIO_CI_APP_PRIVATE_KEY\'] }}" }')],
    ['another place', added('    secrets: inherit\n')],
    ['only on main', release("github.ref == 'refs/heads/main' && vars", 'vars')],
    ['only on main', release(" && vars.PUTEMU_RELEASES == 'on' &&\n", ' &&\n')],
    ['can do more', release('repositories: homebrew-tap\n', 'repositories: homebrew-tap,putio-cli\n')],
    ['can do more', release('permission-contents: write\n', 'permission-contents: write\n          permission-issues: write\n')],
    ['only on main', release('      !cancelled() && github.ref', '      always() || !cancelled() && github.ref')],
    ['only on main', release("formula == 'missing')\n", "formula == 'missing') || github.event_name == 'push'\n")],
    ['no publish job', release('  publish:\n', '  other:\n')],
  ]) {
    const files = ours()
    plant(files)
    assert.throws(() => check(files), error => error.message.includes(expected), expected)
  }
})

// Runs the step that commits, as the workflow has it, in a small tap.
test('release::gate::a_change_of_the_tap_outside_the_formula_stops', t => {
  const [, step] = publishJob(ours()).split('- name: Commit only the formula\n')
  const [, run] = step.split(/ {8}run: \|\n/)
  const script = run.match(/^(?: {10}.*\n)+/)[0].replace(/^ +/gm, '')
  for (const [planted, commits] of [
    [undefined, 2],
    [['Formula/putio-cli.rb', 'changed'], 1],
    [['Formula/new.rb', 'new'], 1],
    [['README.md', 'changed'], 1],
  ]) {
    const folder = temporary(t)
    const tap = join(folder, 'tap')
    const git = (...args) => output('git', args, tap)
    write(tap, 'Formula/putio-cli.rb', 'cli')
    write(tap, 'README.md', 'read me')
    git('init', '-q')
    git('add', '--all')
    git('-c', 'user.name=Robin', '-c', 'user.email=robin@example.com', '-c', 'commit.gpgsign=false',
      'commit', '-qm', 'chore: start')
    write(tap, 'Formula/putemu.rb', 'putemu')
    if (planted) write(tap, ...planted)
    const { status } = spawnSync('bash', ['-eo', 'pipefail', '-c', script], {
      cwd: tap,
      env: { ...process.env, BOT: 'robin[bot]', TAG: 'putemu-v0.0.1', GITHUB_OUTPUT: join(folder, 'out') },
    })
    assert.equal(status === 0, planted === undefined, planted?.[0])
    assert.equal(git('rev-list', '--count', 'HEAD').trim(), String(commits), planted?.[0])
  }
})
