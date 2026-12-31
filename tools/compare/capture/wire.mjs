// How a request leaves this program. A side has exactly one wire, and the default one reaches only an
// emulator on this machine. The one for put.io is in putio.mjs, which no local capture loads.

import http from 'node:http'

import { split } from './guard.mjs'
import { LOCAL } from './putemu.mjs'

const MAX_BODY = 32 * 1024 * 1024
const DEADLINE = 60_000

/** `node:http` and `node:https` follow no redirect. An error never carries the address: it has a token. */
export function exchange(send, options, bytes) {
  return new Promise((resolve, reject) => {
    const failed = () => reject(new Error(`${options.method} request did not finish`))
    const sent = send({ ...options, agent: false, timeout: DEADLINE })
    sent.on('error', failed)
    sent.on('timeout', () => sent.destroy())
    sent.on('response', (response) => {
      const chunks = []
      let size = 0
      response.on('error', failed)
      response.on('aborted', failed)
      response.on('data', (chunk) => {
        size += chunk.length
        if (size > MAX_BODY) sent.destroy()
        else chunks.push(chunk)
      })
      response.on('end', () => {
        const headers = {}
        for (let index = 0; index < response.rawHeaders.length; index += 2) {
          const text = Buffer.from(response.rawHeaders[index + 1], 'latin1').toString('utf8')
          if (!text.includes('\ufffd')) headers[response.rawHeaders[index].toLowerCase()] = text
        }
        resolve({ status: response.statusCode, headers, bytes: Buffer.concat(chunks) })
      })
    })
    sent.end(bytes)
  })
}

export const LOCAL_WIRE = {
  /** What a file says about replies of this wire. */
  origin: 'synthetic',
  place: 'this putemu',
  reaches: (base, origin) => origin === base,
  takesToken: (base, origin) => origin === base,
  uploadBase: (base) => base,
  async request(method, url, headers, bytes) {
    const { origin, path, query } = split(url)
    const local = LOCAL.exec(origin)
    if (!local) throw new Error('only an emulator on this machine gets a request')
    return exchange(http.request, {
      host: '127.0.0.1', port: Number(local[1]), method, path: query ? `${path}?${query}` : path, headers,
    }, bytes)
  },
}
