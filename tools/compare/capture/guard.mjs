// Which requests the capture may send, and which files each of them changes.

export const FOLDER = 'putemu-fixture'
export const CREATE_FOLDER = '/v2/files/create-folder'
export const UPLOAD = '/v2/files/upload'
export const TUS = '/files/'

/** The folder of the comparison, or a folder below it. */
const into = (field) => ({ kind: 'into', field })
/** Only something below the folder of the comparison. */
const below = (field) => ({ kind: 'below', field })
/** Only something in the trash that this run deleted. */
const trashed = (field) => ({ kind: 'trashed', field })

const reads = (method, ...shapes) => shapes.map((shape) => ({ method, shape, effect: 'reads' }))
/** Every place must be in the request. `{}` is the ID in the path. */
const changes = (method, shape, ...places) => ({ method, shape, effect: 'changes', places })
/** Goes on with a tus upload that this run began. */
const continues = (method, shape) => ({ method, shape, effect: 'continues' })

export const ALLOWED = [
  ...reads('GET',
    '/v2/oauth2/validate', '/v2/oauth/grants/', '/v2/oauth/grants', '/v2/oauth/clients/', '/v2/oauth/clients',
    '/v2/oauth/apps/popular',
    '/v2/account/info', '/v2/account/settings', '/v2/account/confirmation/list', '/v2/tunnel/routes',
    '/v2/rss/list', '/v2/config', '/v2/config/{}',
    '/v2/files/list', '/v2/files/list/items-shared-with-you', '/v2/files/{}/next-file', '/v2/files/{}',
    '/v2/files/search',
    '/v2/files/{}/subtitles', '/v2/files/{}/subtitles/{}', '/v2/files/{}/start-from', '/v2/files/{}/url',
    '/v2/files/{}/download', '/v2/files/{}/xspf', '/v2/files/{}/mp4', '/v2/files/{}/mp4/stream',
    '/v2/files/{}/stream', '/v2/files/{}/hls/media.m3u8', '/hls/playlist/{}/{}', '/hls/stream-new/{}/{}',
    '/hls/stream/{}/{}', '/download/{}', '/stream/{}',
    '/v2/transfers/count', '/v2/transfers/list', '/v2/transfers/{}', '/v2/mp4/queue',
    '/v2/trash/list', '/v2/events/list',
    '/v2/friends/list', '/v2/friends/waiting-requests', '/v2/friends/waiting-requests-count', '/v2/files/shared',
    '/v2/files/{}/shared-with-v2', '/v2/public_share/list'),
  ...reads('OPTIONS', '/v2/files/list'),
  ...reads('HEAD', '/stream/{}'),
  ...reads('POST', '/v2/files/list/continue', '/v2/files/search/continue', '/v2/trash/list/continue'),
  changes('POST', '/v2/files/{}/start-from/set', below('{}')),
  changes('GET', '/v2/files/{}/start-from/delete', below('{}')),
  changes('POST', '/v2/files/{}/start-from', below('{}')),
  changes('POST', '/v2/files/{}/start-from/delete', below('{}')),
  changes('POST', '/v2/files/rename', below('file_id')),
  changes('POST', '/v2/files/move', below('file_ids'), into('parent_id')),
  changes('POST', '/v2/files/watch-status', below('file_ids')),
  changes('POST', '/v2/trash/restore', trashed('file_ids')),
  changes('POST', '/v2/trash/delete', trashed('file_ids')),
  changes('POST', '/v2/files/set-sort-by', into('file_id')),
  changes('POST', CREATE_FOLDER, into('parent_id')),
  changes('POST', UPLOAD, into('parent_id')),
  changes('POST', TUS, into('parent_id')),
  continues('HEAD', '/files/{}'),
  continues('PATCH', '/files/{}'),
  changes('POST', '/v2/files/delete', below('file_ids')),
]

/** Fields that never name a file. */
const HARMLESS = [
  'name', 'partial_delete', 'skip_nonexistents', 'skip_owner_check', 'skip_trash', 'sort_by', 'time', 'watched',
]

/** The one change outside the folder: it makes the folder itself. */
export const firstFolder = `name=${FOLDER}&parent_id=0`

/** Splits an address by hand: `URL` would turn `/../` and `/%2e/` into another path. */
export function split(url) {
  const found = /^([a-z]+:\/\/[^/?#]+)(\/[^?#]*)?(?:\?([^#]*))?$/.exec(url)
  if (!found) throw new Error('the address is not valid')
  return { origin: found[1], path: found[2] ?? '/', query: found[3] ?? '' }
}

/** Refuses parts that a server could read as another path. */
function isName(part) {
  const small = part.toLowerCase()
  return !['', '.', '..'].includes(small) && !['%2e', '%2f', '%5c', '\\'].some((hidden) => small.includes(hidden))
}

function fits(shape, path) {
  const expected = shape.split('/')
  const parts = path.split('/')
  return expected.length === parts.length
    && expected.every((name, index) => (name === '{}' ? isName(parts[index]) : name === parts[index]))
}

const WORDS = new Set(ALLOWED.flatMap(({ shape }) => shape.split('/')))

/** The words of a path that are in the list. Any other part can be a key or a name. */
export function pathShape(path) {
  return path.split('/').map((part) => (WORDS.has(part) ? part : '*')).join('/')
}

const ONLY_ITSELF = { place: 'this putemu', reaches: (base, origin) => origin === base }

/** Finds the rule of a request. Without a wire only the one emulator is allowed, so put.io is not. */
export function check(base, method, url, { place, reaches } = ONLY_ITSELF) {
  const { origin, path } = split(url)
  if (!reaches(base, origin)) throw new Error(`${method} goes to a host that is not ${place}`)
  const rule = ALLOWED.find((one) => one.method === method && fits(one.shape, path))
  if (!rule) throw new Error(`${method} ${pathShape(path)} is not in the list of allowed requests`)
  return rule
}

/** Every file that a request names, with the place that names it. */
export function named(places, shape, path, query, form) {
  const parts = path.split('/')
  const fields = shape.split('/').flatMap((name, index) => (name.startsWith('{') ? [['{}', parts[index]]] : []))
  for (const pair of `${query}&${form}`.split('&').filter(Boolean)) {
    const at = pair.indexOf('=')
    fields.push(at < 0 ? [pair, ''] : [pair.slice(0, at), pair.slice(at + 1)])
  }
  const files = []
  for (const [name, value] of fields) {
    const place = places.find((one) => one.field === name)
    if (place) {
      for (const text of value.split(',')) {
        const id = /^\d+$/.test(text) ? Number(text) : NaN
        if (!Number.isSafeInteger(id)) throw new Error(`${name} is not a file id`)
        files.push({ place, id })
      }
    } else if (!HARMLESS.includes(name)) {
      throw new Error(`${name} can name a file`)
    }
  }
  for (const { field } of places) {
    if (!files.some((file) => file.place.field === field)) throw new Error(`the request has no ${field}`)
  }
  return files
}
