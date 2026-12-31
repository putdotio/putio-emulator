// A `putemu` of its own on this machine, with a private home and none of the caller's variables.

import { execFile, spawn } from 'node:child_process'
import { accessSync, constants, mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { promisify } from 'node:util'

const DEADLINE = 10_000
const STOP_DEADLINE = 3_000
const OUTPUT_LIMIT = 32 * 1024 * 1024
export const LOCAL = /^http:\/\/127\.0\.0\.1:(\d+)$/

const running = new Map()
function cleanUp() {
  for (const [child, folder] of running) {
    child.kill('SIGKILL')
    rmSync(folder, { recursive: true, force: true })
  }
  running.clear()
}
process.once('exit', cleanUp)
for (const [signal, code] of [['SIGINT', 130], ['SIGTERM', 143]]) {
  process.once(signal, () => process.exit(code))
}

function within(promise, time, what) {
  let timer
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} took more than ${time} ms`)), time)
  })
  return Promise.race([promise, late]).finally(() => clearTimeout(timer))
}

export class Putemu {
  static async start(program) {
    if (!isAbsolute(program)) throw new Error('the path of putemu must be absolute')
    if (!statSync(program).isFile()) throw new Error('putemu is not a file')
    accessSync(program, constants.X_OK)
    const folder = mkdtempSync(join(tmpdir(), 'putemu-capture-'))
    // Nothing else of the caller's environment, so no token and no proxy gets in.
    const options = { cwd: folder, env: { HOME: folder, XDG_CACHE_HOME: join(folder, 'cache'), TMPDIR: folder } }
    const child = spawn(program, ['--json', '--port', '0', 'start'], { ...options, stdio: ['ignore', 'pipe', 'ignore'] })
    running.set(child, folder)
    const putemu = new Putemu()
    Object.assign(putemu, { program, options, child, folder })
    putemu.ended = new Promise((resolve) => {
      child.once('error', resolve)
      child.once('exit', resolve)
    })
    try {
      const line = await within(new Promise((resolve, reject) => {
        let text = ''
        child.stdout.setEncoding('utf8')
        child.stdout.on('data', (more) => {
          // The rest is one line for each request. It is read, so putemu never waits, and dropped.
          if (text.includes('\n')) return
          text += more
          if (text.includes('\n')) resolve(text.split('\n')[0])
        })
        putemu.ended.then(() => reject(new Error('putemu did not start')))
      }), DEADLINE, 'the start of putemu')
      const { url, token } = JSON.parse(line)
      if (!LOCAL.test(url)) throw new Error('putemu names a host that is not this machine')
      if (typeof token !== 'string' || token === '') throw new Error('putemu names no token')
      Object.assign(putemu, { base: url, token })
      return putemu
    } catch (error) {
      await putemu.stop()
      throw error
    }
  }

  /** The lines of `operations` or `log`. */
  async lines(name) {
    const { stdout } = await promisify(execFile)(
      this.program, ['--json', '--port', LOCAL.exec(this.base)[1], name],
      { ...this.options, timeout: DEADLINE, maxBuffer: OUTPUT_LIMIT },
    )
    return stdout.split('\n').filter(Boolean).map((line) => JSON.parse(line))
  }

  async stop() {
    this.child.kill('SIGTERM')
    try {
      await within(this.ended, STOP_DEADLINE, 'the stop of putemu')
    } catch {
      this.child.kill('SIGKILL')
      await this.ended
    } finally {
      running.delete(this.child)
      rmSync(this.folder, { recursive: true, force: true })
    }
  }
}
