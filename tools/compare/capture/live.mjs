// The comparison with put.io, for an operator with a test account:
//
//   node capture/live.mjs --ask-put.io PUTEMU COMPARE
//
// It keeps copies of the sample files in one folder of that account. Nothing else starts it: no test,
// no check and no other file. Replies stay in memory and go to COMPARE through a pipe.

import { spawn } from 'node:child_process'
import { accessSync, constants, readFileSync } from 'node:fs'
import { isAbsolute } from 'node:path'
import { fileURLToPath } from 'node:url'

import { journey } from './areas.mjs'
import { captureText } from './file.mjs'
import { copy, nameFiles } from './fixture.mjs'
import { LOCAL, Putemu } from './putemu.mjs'
import { PUT_IO, overTls, putIoWire } from './putio.mjs'
import { valuesOf } from './questions.mjs'
import { Side } from './side.mjs'
import { LOCAL_WIRE } from './wire.mjs'

export const LIVE_TOKEN = 'PUTIO_TEST_TOKEN'
export const SWITCH = '--ask-put.io'
const USAGE = `Usage: node capture/live.mjs ${SWITCH} PUTEMU COMPARE

  Compares putemu with put.io. It changes the test account of ${LIVE_TOKEN}, only below the folder
  putemu-fixture. PUTEMU and COMPARE are absolute paths. README.md says how to set the token`
/** They can print or save a request, or weaken the check of the host. */
const UNSAFE = [
  'NODE_DEBUG', 'NODE_DEBUG_NATIVE', 'NODE_OPTIONS', 'NODE_TLS_REJECT_UNAUTHORIZED', 'NODE_EXTRA_CA_CERTS',
  'NODE_USE_ENV_PROXY', 'NODE_V8_COVERAGE', 'SSLKEYLOGFILE', 'SSL_CERT_FILE', 'SSL_CERT_DIR',
]
const OUTPUT_LIMIT = 8 * 1024 * 1024
const COMPARE_DEADLINE = 120_000

/** Only our own errors are shown. One of Node.js can quote a reply. */
function reasonOf(error) {
  if (error?.constructor === Error && error.code === undefined) return error.message
  return 'something that this program does not expect. Its details can hold a live value, so they are not shown'
}

/** Runs COMPARE with both sides on its standard input and with no variable at all. */
function compare(program, live, putemu) {
  return new Promise((resolve, reject) => {
    const failed = () => reject(new Error('the comparison program did not finish'))
    const child = spawn(program, ['-'], { env: {}, stdio: ['pipe', 'pipe', 'pipe'], timeout: COMPARE_DEADLINE, killSignal: 'SIGKILL' })
    const output = { stdout: '', stderr: '' }
    for (const name of ['stdout', 'stderr']) {
      child[name].setEncoding('utf8')
      child[name].on('data', (text) => {
        output[name] += text
        if (output[name].length > OUTPUT_LIMIT) child.kill('SIGKILL')
      })
    }
    child.on('error', failed)
    // It can end before it read everything. Its exit code says why.
    child.stdin.on('error', () => {})
    child.on('close', (code) => {
      if (code === 0 || code === 1) resolve({ code, report: output.stdout })
      else if (code === 2 && /^compare: [^\n]*\n$/.test(output.stderr)) reject(new Error(output.stderr.trim()))
      else failed()
    })
    child.stdin.end(`[${live},${putemu}]`)
  })
}

/** An old COMPARE must fail before put.io gets a request. */
async function tryOut(program) {
  const example = (name) => readFileSync(new URL(`../examples/${name}.json`, import.meta.url), 'utf8')
  const { code, report } = await compare(program, example('live'), example('putemu'))
  if (code !== 0 || !report.includes('This proves nothing about put.io itself')) {
    throw new Error('the comparison program does not know the example files')
  }
}

/** Gives `putemu` the sort order of the account, because new folders show it. Only `putemu` is changed. */
async function sortLike(ours, live, operations) {
  if (!LOCAL.test(ours.base)) throw new Error('only putemu can change its settings')
  const sort = (await live.json('/v2/account/settings')).settings?.sort_by
  if (!valuesOf(operations, 'files.set-sort-by', 'sort_by').includes(sort)) {
    throw new Error('the account has a sort order that putemu does not know')
  }
  const form = Buffer.from(`sort_by=${sort}`)
  const { status } = await LOCAL_WIRE.request('POST', `${ours.base}/v2/account/settings`, {
    authorization: `Bearer ${ours.token}`, 'content-type': 'application/x-www-form-urlencoded',
    'content-length': form.length,
  }, form)
  if (status !== 200) throw new Error('putemu did not save the sort order')
}

async function ask(program, token, send) {
  const started = []
  const start = async () => {
    const putemu = await Putemu.start(program)
    started.push(putemu)
    return putemu
  }
  try {
    const source = await Side.open(await start())
    const putemu = await start()
    const operations = await putemu.lines('operations')
    const live = await Side.open({ base: PUT_IO, token }, putIoWire(send))
    await copy(source, live)
    const ours = await Side.open(putemu)
    await nameFiles(ours, 0)
    await sortLike(ours, live, operations)

    const askedLive = await journey(live, operations)
    const asked = await journey(ours, operations)
    return [
      captureText('live', live, askedLive),
      captureText('putemu', ours, asked, operations, await putemu.lines('log')),
    ]
  } finally {
    await Promise.all(started.map((putemu) => putemu.stop()))
  }
}

/**
 * Returns 0 for a clean comparison, 1 for a difference or a missing proof, and 2 when it did not
 * compare. The caller gives the way to put.io, so a test can never reach it by mistake.
 */
export async function run({ args, env, execArgv, send, say, complain }) {
  const refuse = (why) => {
    complain(why)
    return 2
  }
  const token = env[LIVE_TOKEN]
  // Nothing that starts later finds it.
  delete env[LIVE_TOKEN]
  if (args.length !== 3 || args[0] !== SWITCH) return refuse(USAGE)
  const unsafe = UNSAFE.find((name) => env[name] !== undefined)
  if (unsafe) return refuse(`live: unset ${unsafe} first`)
  if (execArgv.length > 0) return refuse('live: start node without options of its own')
  if (env.CI !== undefined) return refuse('live: this does not run in CI')
  if (token === undefined) return refuse(`live: set ${LIVE_TOKEN} to the token of a test account`)
  if (!/^[\w-]{8,}$/.test(token)) return refuse(`live: ${LIVE_TOKEN} is not a token`)
  const [, putemu, program] = args
  try {
    for (const path of [putemu, program]) {
      if (!isAbsolute(path)) throw new Error('the paths of putemu and of the comparison must be absolute')
      try {
        accessSync(path, constants.X_OK)
      } catch {
        throw new Error('putemu or the comparison is not a program')
      }
    }
    await tryOut(program)
    const { code, report } = await compare(program, ...await ask(putemu, token, send))
    say(report.trimEnd())
    return code
  } catch (error) {
    return refuse(`live: ${reasonOf(error)}`)
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.exitCode = await run({
    args: process.argv.slice(2), env: process.env, execArgv: process.execArgv, send: overTls,
    say: (text) => console.log(text), complain: (text) => console.error(text),
  })
}
