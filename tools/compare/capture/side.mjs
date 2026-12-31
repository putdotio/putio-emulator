// One account: of a local `putemu`, or of put.io when live.mjs gives its wire. Both answer the same
// questions under the same rules.

import { CREATE_FOLDER, FOLDER, TUS, UPLOAD, check, firstFolder, named, split } from './guard.mjs'
import { LOCAL_WIRE } from './wire.mjs'

const ORIGIN = 'http://127.0.0.1:4330'
const BOUNDARY = 'putemu-fixture-boundary'
const MAX_DEPTH = 20

export const ACCOUNT = { token: 'account' }
export const DOWNLOAD = { token: 'download' }
export const NO_TOKEN = { token: 'none' }
export const WRONG_TOKEN = { token: 'wrong' }

export class Answer {
  constructor(status, headers, bytes) {
    Object.assign(this, { status, headers, bytes })
  }

  json() {
    if (this.status !== 200) throw new Error(`status ${this.status}`)
    try {
      return JSON.parse(this.bytes.toString())
    } catch {
      // The error of the parser quotes the reply.
      throw new Error('a reply is not JSON')
    }
  }

  location() {
    if (!this.headers.location) throw new Error('the reply does not redirect')
    return this.headers.location
  }

  links() {
    return this.bytes.toString().split(/["\n]/).filter((part) => part.startsWith('http'))
  }
}

function multipart({ parent, name, content }) {
  const field = (title, value) =>
    `--${BOUNDARY}\r\nContent-Disposition: form-data; name="${title}"\r\n\r\n${value}\r\n`
  return Buffer.concat([
    Buffer.from(`${field('parent_id', parent)}${field('filename', name)}--${BOUNDARY}\r\n`
      + `Content-Disposition: form-data; name="file"; filename="${name}"\r\n`
      + 'Content-Type: application/octet-stream\r\n\r\n'),
    content,
    Buffer.from(`\r\n--${BOUNDARY}--\r\n`),
  ])
}

const base64 = (value) => Buffer.from(String(value)).toString('base64')

export class Side {
  static async open({ base, token }, wire) {
    const side = new Side(base, token, wire)
    const { info } = await side.json('/v2/account/info?download_token=1')
    for (const name of ['download_token', 'username']) {
      if (typeof info?.[name] !== 'string' || info[name] === '') throw new Error(`the account has no ${name}`)
    }
    side.downloadToken = info.download_token
    side.username = info.username
    return side
  }

  constructor(base, token, wire = LOCAL_WIRE) {
    this.wire = wire
    this.base = base
    this.token = token
    this.names = new Map()
    /** The folder that stands for the root folder. Without it this side refuses every change. */
    this.root = undefined
    /** Files below that folder that this side put in the trash, and those it deleted for good. */
    this.trashed = new Set()
    this.gone = new Set()
    /** The addresses of the tus uploads that this side began. */
    this.begun = new Set()
  }

  /** put.io takes uploads on another host. */
  get uploadUrl() { return this.wire.uploadBase(this.base) + UPLOAD }

  get tusUrl() { return this.wire.uploadBase(this.base) + TUS }

  name(id, name) { this.names.set(id, name) }

  id(name) {
    const ids = [...this.names].filter(([, known]) => known === name).map(([id]) => id)
    if (ids.length === 0) throw new Error(`there is no ${name}`)
    return Math.min(...ids)
  }

  /** `body` has one of: `form`, `upload`, `begin` or `rest`. */
  async send(method, path, { token } = ACCOUNT, headers = {}, body = {}) {
    let url = path.startsWith('http') ? path : this.base + path
    const rule = check(this.base, method, url, this.wire)
    const changed = await this.guard(rule, url, body)
    const forGood = url.split(/[?&]/).includes('skip_trash=true')
    const value = { account: this.token, download: this.downloadToken, wrong: 'nope' }[token]
    if (value !== undefined && !this.wire.takesToken(this.base, split(url).origin) && !this.begun.has(url)) {
      throw new Error(`${method} ${rule.shape} was refused: this host does not get a token`)
    }
    const all = { origin: ORIGIN, ...headers }
    let bytes = Buffer.alloc(0)
    // The web app sends the token of a tus upload in a header.
    if (rule.effect === 'continues' || body.begin) {
      all['tus-resumable'] = '1.0.0'
      if (value !== undefined) all.authorization = `token ${value}`
    } else if (value !== undefined) {
      url += `${url.includes('?') ? '&' : '?'}oauth_token=${value}`
    }
    if (body.form !== undefined) {
      all['content-type'] = 'application/x-www-form-urlencoded'
      bytes = Buffer.from(body.form)
    } else if (body.upload) {
      all['content-type'] = `multipart/form-data; boundary=${BOUNDARY}`
      bytes = multipart(body.upload)
    } else if (body.begin) {
      const { parent, name, length } = body.begin
      all['upload-length'] = length
      all['upload-metadata'] = `name ${base64(name)},parent_id ${base64(parent)},type ${base64('video/mp4')}`
    } else if (body.rest) {
      all['content-type'] = 'application/offset+octet-stream'
      all['upload-offset'] = body.rest.offset
      bytes = body.rest.content
    }
    if (bytes.length > 0 || method === 'POST' || method === 'PATCH') all['content-length'] = bytes.length
    const reply = await this.wire.request(method, url, all, bytes)
    const answer = new Answer(reply.status, reply.headers, reply.bytes)
    if (body.begin && answer.status === 201 && answer.headers.location) this.begun.add(answer.headers.location)
    if (answer.status === 200) this.remember(rule.shape, forGood, changed)
    return answer
  }

  /** Refuses to change a file that is not below the folder. Returns the files that the request changes. */
  async guard({ method, shape, effect, places }, url, body) {
    if (effect === 'reads') return []
    const refuse = (why) => { throw new Error(`${method} ${shape} was refused: ${why}`) }
    if (effect === 'continues') return this.begun.has(url) ? [] : refuse('it is not from this run')
    if (body.rest) refuse('it does not send bytes')
    const parent = (body.upload ?? body.begin)?.parent
    const form = parent === undefined ? body.form ?? '' : `parent_id=${parent}`
    const { path, query } = split(url)
    let files
    try {
      files = named(places, shape, path, query, form)
    } catch (error) {
      refuse(error.message)
    }
    if (shape === CREATE_FOLDER && this.root === undefined && form === firstFolder) return []
    for (const { place, id } of files) {
      if (!await this.isOwn(place, id)) refuse(`it names a file that is not below ${FOLDER}`)
    }
    return files.map(({ id }) => id)
  }

  async isOwn({ kind }, id) {
    if (kind === 'trashed') return this.trashed.has(id) || this.gone.has(id)
    if (kind === 'into' && id === this.root) return true
    return await this.isBelow(id) ?? this.gone.has(id)
  }

  /** A restored file is an ordinary file again: the next change asks where it is. */
  remember(shape, forGood, files) {
    for (const file of files) {
      if (shape === '/v2/files/delete') (forGood ? this.gone : this.trashed).add(file)
      if (shape === '/v2/trash/restore' || shape === '/v2/trash/delete') this.trashed.delete(file)
      if (shape === '/v2/trash/delete') this.gone.add(file)
    }
  }

  /** Asks the account itself, so no list here can be wrong. Undefined when it does not have the file. */
  async isBelow(file) {
    if (this.root === undefined) return false
    let next = file
    for (let depth = 0; depth < MAX_DEPTH; depth += 1) {
      if (next === 0 || next === this.root) return next === this.root && file !== this.root
      const answer = await this.get(`/v2/files/list?parent_id=${next}&per_page=1`)
      if (answer.status === 404) return next === file ? undefined : false
      next = answer.json().parent?.parent_id ?? 0
    }
    return false
  }

  get(path) { return this.send('GET', path) }

  post(path, form) { return this.send('POST', path, ACCOUNT, {}, { form }) }

  async json(path) { return (await this.get(path)).json() }

  upload(parent, name, content) {
    return this.send('POST', this.uploadUrl, ACCOUNT, {}, { upload: { parent, name, content } })
  }
}
