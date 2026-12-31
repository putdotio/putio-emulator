// Asks the questions of one side and keeps every reply as the server sent it. The label decides in
// question.blood which part of a reply counts, so nothing is left out or changed here.

import { readFileSync } from 'node:fs'
import { setTimeout as sleep } from 'node:timers/promises'

import { SCRATCH, idOf } from './fixture.mjs'
import { CREATE_FOLDER, UPLOAD } from './guard.mjs'
import { ACCOUNT } from './side.mjs'

/** Every form of a flag that clients and people use. */
export const FLAG_VALUES = ['1', 'true', 'True', 'yes', '0', 'false', '']
/** Longer than every made-up limit of `putemu` for a text. */
export const LONG_TEXT = 'x'.repeat(300)

export function asset(name) {
  return readFileSync(new URL(`../../../assets/${name}`, import.meta.url))
}

/** Every value that `putemu` knows for an option. */
export function valuesOf(operations, operation, option) {
  const known = operations.find((one) => one.name === operation)
  const values = (known?.query[option] ?? known?.form[option])?.one_of
  if (!Array.isArray(values) || values.length === 0) throw new Error('the option has no list of values')
  return values
}

export class Questions {
  constructor(side, operations) {
    this.side = side
    this.operations = operations
    this.asked = []
  }

  values(operation, option) { return valuesOf(this.operations, operation, option) }

  add(question, method, path, form, answer) {
    this.asked.push({ question, method, path, form, answer })
    return answer
  }

  get(question, path) { return this.send(question, 'GET', path) }

  async send(question, method, path, token = ACCOUNT, headers = {}) {
    return this.add(question, method, path, '', await this.side.send(method, path, token, headers))
  }

  async post(question, path, form) {
    return this.add(question, 'POST', path, form, await this.side.post(path, form))
  }

  async upload(question, parent, name) {
    const answer = await this.side.upload(parent, name, asset('counter.srt'))
    if (answer.status === 200) this.side.name(idOf(answer.json().file), name)
    return this.add(question, 'POST', UPLOAD, `parent_id=${parent}&filename=${name}&file=${name}`, answer)
  }

  /** Uploads a copy of a sample in two pieces, and asks in between how far it came. */
  async tus(parent, name) {
    const content = asset('counter.srt')
    const half = content.length >> 1
    const part = async (question, method, url, body) => this.add(
      question, method, url, method === 'PATCH' ? 'body=x' : '', await this.side.send(method, url, ACCOUNT, {}, body),
    )
    const begun = await part('begin a tus upload', 'POST', this.side.tusUrl, {
      begin: { parent, name, length: content.length },
    })
    const address = begun.location()
    for (const [question, method, body] of [
      ['send half of a tus upload', 'PATCH', { rest: { offset: 0, content: content.subarray(0, half) } }],
      ['ask how far a tus upload came', 'HEAD', {}],
      ['send a wrong part of a tus upload', 'PATCH', { rest: { offset: 1, content: Buffer.from('x') } }],
      ['send the rest of a tus upload', 'PATCH', { rest: { offset: half, content: content.subarray(half) } }],
    ]) {
      const answer = await part(question, method, address, body)
      const id = answer.headers['putio-file-id']
      if (id !== undefined) {
        this.side.name(idOf({ id: Number(id) }), name)
        await this.get('the file of a tus upload', `/v2/files/${id}`)
      }
    }
  }

  /** Makes a folder, and calls it by its path on both sides. */
  async create(question, parent, path) {
    const answer = await this.post(question, CREATE_FOLDER, `name=${path.split('/').at(-1)}&parent_id=${parent}`)
    const id = idOf(answer.json().file)
    this.side.name(id, path)
    return id
  }

  scratch(question) {
    if (this.side.root === undefined) throw new Error('there is no folder to work in')
    return this.create(question, this.side.root, SCRATCH)
  }

  /** Files of the same second are sorted by name, so an order of dates must not depend on speed. */
  nextSecond() { return sleep(1100) }

  /** A restore can finish after its reply. */
  async waitFor(file) {
    for (let turn = 0; turn < 40; turn += 1) {
      if ((await this.side.get(`/v2/files/${file}`)).status === 200) return
      await sleep(500)
    }
    throw new Error('a restored file did not come back')
  }
}
