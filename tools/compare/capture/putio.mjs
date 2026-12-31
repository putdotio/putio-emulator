// The only way to put.io. Only live.mjs loads this file, and only an operator starts that.

import https from 'node:https'

import { split } from './guard.mjs'
import { exchange } from './wire.mjs'

export const PUT_IO = 'https://api.put.io'
const UPLOADS = 'https://upload.put.io'
/** No port, no user name and no other scheme. */
const HOST = /^https:\/\/((?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+put\.io)$/

export const overTls = (options, bytes) => exchange(https.request, options, bytes)

/** `send` is `overTls`. Tests give a fake, so there is no option or variable that changes it. */
export function putIoWire(send) {
  return {
    origin: 'put.io',
    place: 'put.io',
    reaches: (base, origin) => base === PUT_IO && HOST.test(origin),
    /** Storage hosts get signed links, never the token of the account. */
    takesToken: (_, origin) => origin === PUT_IO || origin === UPLOADS,
    uploadBase: () => UPLOADS,
    async request(method, url, headers, bytes) {
      const { origin, path, query } = split(url)
      const host = HOST.exec(origin)?.[1]
      if (!host) throw new Error('only put.io gets a request of this side')
      return send({
        protocol: 'https:', host, servername: host, port: 443, method, path: query ? `${path}?${query}` : path,
        headers: { ...headers, 'user-agent': 'putemu-compare' }, rejectUnauthorized: true,
      }, bytes)
    },
  }
}
