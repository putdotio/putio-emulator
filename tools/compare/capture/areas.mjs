// What the comparison asks, area by area and in this order. tables.blood has the differences that
// stay and the options that no question sends.

import { MISSING, makeMissing } from './fixture.mjs'
import { CREATE_FOLDER } from './guard.mjs'
import { FLAG_VALUES, LONG_TEXT, Questions } from './questions.mjs'
import { DOWNLOAD, NO_TOKEN, WRONG_TOKEN } from './side.mjs'

export const FILMS = 'Films'
export const SHOWS = 'Shows'
export const VIDEO = 'Films/Northbound (2019).mp4'
export const SUBTITLE = 'Films/Northbound (2019).en.srt'
export const EPISODE = 'Shows/Low Tide/Low Tide – Episode 1.mp4'
const LAST_EPISODE = 'Shows/Low Tide/Low Tide – Episode 2.mp4'

const LIST_FLAGS = [
  'breadcrumbs', 'codecs_parent', 'hidden', 'media_info_parent', 'media_metadata', 'media_metadata_parent',
  'mp4_status', 'mp4_status_parent', 'mp4_stream_url', 'mp4_stream_url_parent', 'no_cursor', 'stream_url',
  'stream_url_parent', 'total', 'video_metadata', 'video_metadata_parent',
]
const DETAILS_FLAGS = [
  'codecs', 'media_info', 'media_metadata', 'mp4_status', 'mp4_stream_url', 'start_from', 'stream_url',
  'video_metadata',
]
const BAD_TOKENS = [['a wrong', WRONG_TOKEN], ['no', NO_TOKEN]]
const FOR_GOOD = '/v2/files/delete?skip_trash=true'

const allFlags = (names, value) => names.map((name) => `${name}=${value}`).join('&')
const list = (id) => `/v2/files/list?parent_id=${id}`
const file = (id, rest) => `/v2/files/${id}/${rest}`

function textOf(value, what) {
  if (typeof value !== 'string') throw new Error(`there is no ${what}`)
  return value
}

const cursorOf = (body) => `cursor=${encodeURIComponent(textOf(body.cursor, 'cursor'))}`

async function auth(ask) {
  await ask.get('validate', '/v2/oauth2/validate')
  for (const [name, token] of BAD_TOKENS) {
    await ask.send(`validate with ${name} token`, 'GET', '/v2/oauth2/validate', token)
  }
  for (const path of ['grants/', 'grants', 'clients/', 'clients', 'apps/popular']) {
    await ask.get(`oauth ${path}`, `/v2/oauth/${path}`)
  }
}

async function account(ask) {
  const info = '/v2/account/info'
  for (const [name, token] of BAD_TOKENS) await ask.send(`account with ${name} token`, 'GET', info, token)
  await ask.get('account', info)
  for (const option of ['download_token', 'features', 'intercom', 'pas', 'profitwell', 'push_token', 'sharing']) {
    for (const value of FLAG_VALUES) await ask.get(`account + ${option}=${value}`, `${info}?${option}=${value}`)
  }
  await ask.get('account + platform', `${info}?platform=web`)
  await ask.get('confirmations', '/v2/account/confirmation/list')
  await ask.get('confirmations + type', '/v2/account/confirmation/list?type=mail_change')
  await ask.get('routes', '/v2/tunnel/routes')
  await ask.get('RSS feeds', '/v2/rss/list')
  await ask.get('a config value', '/v2/config/autoplay_next_video')
  await ask.get('a missing config value', '/v2/config/putemu-missing')
  await ask.get('settings', '/v2/account/settings')
  await ask.get('config', '/v2/config')
}

async function files(ask) {
  const { side } = ask
  const [missing, films, video, subtitle, episode] = [MISSING, FILMS, VIDEO, SUBTITLE, EPISODE].map((name) => side.id(name))

  // Both sides must have opened these two before the lists show when.
  const link = (await side.send('GET', file(video, 'stream'), DOWNLOAD)).location()
  await side.send('GET', link, NO_TOKEN)
  await side.get(file(episode, 'hls/media.m3u8'))

  await ask.send('list with the download token', 'GET', '/v2/files/list', DOWNLOAD)
  await ask.get('list the root', '/v2/files/list')
  await ask.get('list the root + parent_id', list(0))
  for (const [name, id] of [['a folder', films], ['a video', video], ['a text file', subtitle]]) {
    for (const [title, path, mark, flags] of [
      [`list ${name}`, list(id), '&', LIST_FLAGS],
      [`details of ${name}`, `/v2/files/${id}`, '?', DETAILS_FLAGS],
    ]) {
      await ask.get(title, path)
      for (const flag of flags) await ask.get(`${title} + ${flag}=1`, `${path}${mark}${flag}=1`)
      for (const value of FLAG_VALUES) {
        await ask.get(`${title} + every flag ${value}`, `${path}${mark}${allFlags(flags, value)}`)
      }
    }
  }
  const shared = '/v2/files/list/items-shared-with-you'
  await ask.get('shared with you', shared)
  await ask.get('shared with you', list(-2))
  for (const path of [`${shared}?`, `${list(-2)}&`]) {
    await ask.get('shared with you, only NOPE', `${path}file_type=NOPE`)
  }
  for (const value of FLAG_VALUES) await ask.get('shared with you', `${shared}?${allFlags(LIST_FLAGS, value)}`)
  for (const value of FLAG_VALUES) {
    await ask.get(`one page with no_cursor=${value}`, `${list(films)}&per_page=1&no_cursor=${value}`)
  }
  for (const type of ['video/mp4', 'video', 'nope']) {
    await ask.get(`list only content ${type}`, `${list(films)}&content_type=${type}`)
  }
  await ask.get('details of a missing file', `/v2/files/${missing}`)
  await ask.get('details of the root', '/v2/files/0')
  for (const type of ['VIDEO', 'TEXT', 'FOLDER', 'VIDEO,TEXT', 'NOPE']) {
    await ask.get(`list only ${type}`, `${list(films)}&file_type=${type}`)
  }

  const search = '/v2/files/search'
  await ask.get('search without a page size', `${search}?query=northbound`)
  for (const query of ['northbound', 'Low+Tide', 'episode', 'tide+1', '1+tide', 'srt', 'north', 'bound']) {
    await ask.get(`search ${query}`, `${search}?query=${query}&per_page=1000`)
  }
  for (const option of ['type', 'file_type']) {
    for (const kind of ['VIDEO', 'TEXT,PDF']) {
      await ask.get(`search + ${option}=${kind}`, `${search}?query=northbound&per_page=1000&${option}=${kind}`)
    }
  }
  await ask.get('search for nothing', `${search}?query=&per_page=1`)
  await ask.get('search without a query', `${search}?per_page=1`)
  await ask.get('search for a long text', `${search}?query=${LONG_TEXT}`)
  const found = cursorOf(await side.json(`${search}?query=tide&per_page=1`))
  for (const [name, query, form] of [
    ['', '', found], [' + per_page', '?per_page=1', found], [' + per_page in the form', '', `${found}&per_page=1`],
  ]) {
    await ask.post(`second page of a search${name}`, `${search}/continue${query}`, form)
  }
  await ask.post('a wrong search cursor', `${search}/continue`, 'cursor=zzz')
  await ask.get('list a missing folder', list(missing))

  let page = (await ask.get('first page', `${list(films)}&per_page=1`)).json()
  await ask.post('page 2 + per_page in the form', '/v2/files/list/continue', `${cursorOf(page)}&per_page=1`)
  for (let number = 2; typeof page.cursor === 'string'; number += 1) {
    page = (await ask.post(`page ${number}`, '/v2/files/list/continue?per_page=1', cursorOf(page))).json()
  }
  await ask.post('a wrong cursor', '/v2/files/list/continue', 'cursor=zzz')

  await ask.get('next video', file(episode, 'next-file?file_type=VIDEO'))
  await ask.get('next video after the last one', file(side.id(LAST_EPISODE), 'next-file?file_type=VIDEO'))
  await ask.get('next file without a type', file(episode, 'next-file'))
  await ask.get('missing file: next-file?file_type=VIDEO', file(missing, 'next-file?file_type=VIDEO'))
  await ask.send('browser preflight', 'OPTIONS', '/v2/files/list', NO_TOKEN, {
    'access-control-request-method': 'POST', 'access-control-request-headers': 'content-type',
  })
}

async function playback(ask) {
  const { side } = ask
  const [missing, films, video, subtitle, episode] = [MISSING, FILMS, VIDEO, SUBTITLE, EPISODE].map((name) => side.id(name))
  const download = (question, path) => ask.send(question, 'GET', path, DOWNLOAD)
  const open = (question, link, headers) => ask.send(question, 'GET', link, NO_TOKEN, headers)

  const link = (await download('stream', file(video, 'stream'))).location()
  await ask.get('stream with the account token', file(video, 'stream'))
  for (const [name, token] of BAD_TOKENS) {
    await ask.send(`stream with ${name} token`, 'GET', file(video, 'stream'), token)
  }

  const tracks = (await ask.get('subtitles', file(video, 'subtitles'))).json()
  await ask.get('subtitles of a video without them', file(episode, 'subtitles'))
  const track = textOf(tracks.subtitles[0]?.url, 'subtitle')
  await open('subtitle file', track)
  await open('subtitle file + format', `${track}&format=webvtt`)
  await ask.get('a missing subtitle', file(video, 'subtitles/nope'))

  const position = file(video, 'start-from')
  await ask.get('position', position)
  await ask.post('set the position', `${position}/set`, 'time=42')
  await ask.get('position after set', position)
  await ask.get('list after set', list(films))
  await ask.post('set a position with a fraction', `${position}/set`, 'time=30.7')
  await ask.get('position after a fraction', position)
  await ask.get('clear the position', `${position}/delete`)
  await ask.get('position after clear', position)
  await ask.post('set no position', `${position}/set`, '')
  await ask.post('set a negative position', `${position}/set`, 'time=-1')
  await ask.post('save the position', position, 'time=42')
  await ask.get('position after save', position)
  await ask.post('clear the position with a post', `${position}/delete`, '')
  await ask.get('position after that', position)
  await ask.get('position of a folder', file(films, 'start-from'))
  await ask.get('position of a text file', file(subtitle, 'start-from'))

  for (const [name, id] of [['a video', video], ['a folder', films], ['a missing file', missing]]) {
    await ask.get(`storage address of ${name}`, file(id, 'url'))
    await download(`download of ${name}`, file(id, 'download'))
  }
  for (const [name, id] of [
    ['a video', video], ['a folder', films], ['a folder of folders', side.id(SHOWS)],
    ['a folder of videos', side.id('Shows/Low Tide')], ['a subtitle', subtitle], ['a missing file', missing],
  ]) {
    await download(`VLC playlist of ${name}`, file(id, 'xspf'))
  }
  await open('downloaded video', textOf((await side.json(file(video, 'url'))).url, 'storage address'))
  const hls = file(video, 'hls/media.m3u8')
  for (const languages of ['eng', 'fre', 'nope', '']) {
    await ask.get(`subtitles + languages=${languages}`, file(video, `subtitles?languages=${languages}`))
    await download(`HLS + subtitle_languages=${languages}`, `${hls}?subtitle_languages=${languages}`)
  }
  await ask.get('conversion', file(video, 'mp4'))
  await ask.get('conversion of a folder', file(films, 'mp4'))
  await download('converted video', file(video, 'mp4/stream'))
  await download('stream of a folder', file(films, 'stream'))
  for (const rest of ['subtitles', 'start-from', 'mp4', 'stream', 'hls/media.m3u8', 'mp4/stream']) {
    await ask.get(`missing file: ${rest}`, file(missing, rest))
  }

  await ask.send('video file, headers only', 'HEAD', link, NO_TOKEN)
  await open('video file', link)
  for (const range of ['bytes=0-99', 'bytes=1000-', 'bytes=-500', 'bytes=99999999-']) {
    await open(`video ${range}`, link, { range })
  }

  const master = (await download('HLS', hls)).links()
  for (const count of [0, 1]) {
    await download(`HLS + max_subtitle_count ${count}`, `${hls}?max_subtitle_count=${count}`)
  }
  for (const query of [...FLAG_VALUES.map((value) => `original=${value}`), 'max_subtitle_count=-1', 'subtitle_key=all']) {
    await download(`HLS + ${query}`, `${hls}?${query}`)
  }
  await download('HLS without subtitles', file(episode, 'hls/media.m3u8'))
  await download('HLS of a text file', file(subtitle, 'hls/media.m3u8'))
  if (master.length !== 3) throw new Error('the HLS playlist has other links than expected')
  const [pictures, keyframes, subtitles] = master
  await open('HLS video playlist without a token', pictures.split('?')[0])
  const segments = (await open('HLS video playlist', pictures)).links()
  await open('HLS segment', textOf(segments[0], 'segment'))
  await open('HLS keyframes', keyframes)
  const cues = (await open('HLS subtitle playlist', subtitles)).links()
  await open('HLS subtitle', textOf(cues[0], 'subtitle segment'))
}

async function organize(ask) {
  const { side } = ask
  const [films, video, subtitle] = [FILMS, VIDEO, SUBTITLE].map((name) => side.id(name))
  const rename = '/v2/files/rename'
  const move = '/v2/files/move'
  const watch = '/v2/files/watch-status'

  const scratch = await ask.scratch('create a folder')
  const gone = await ask.create('create a folder in it', scratch, 'Scratch/Gone')
  await ask.get('who a new folder is shared with', file(gone, 'shared-with-v2'))
  await ask.post('delete for good', FOR_GOOD, `file_ids=${gone}`)
  await ask.get('who a missing folder is shared with', file(gone, 'shared-with-v2'))
  await ask.get('list after a delete', list(scratch))

  const alpha = await ask.create('create Alpha', scratch, 'Scratch/Alpha')
  const beta = await ask.create('create Beta', scratch, 'Scratch/Beta')
  for (const [name, value, parent] of [
    ['a name that exists', 'Alpha', scratch], ['a name in capitals', 'ALPHA', scratch], ['no name', '', scratch],
    ['a name with a slash', 'a%2Fb', scratch], ['a long name', LONG_TEXT, scratch],
    ['a missing parent', 'New', gone], ['a file as parent', 'New', video],
  ]) {
    await ask.post(`create a folder with ${name}`, CREATE_FOLDER, `name=${value}&parent_id=${parent}`)
  }
  for (const [name, id, value] of [
    ['a folder', alpha, 'Gamma'], ['to the same name', alpha, 'Gamma'], ['to a name that exists', alpha, 'Beta'],
    ['to no name', alpha, ''], ['to a name with a slash', alpha, 'a%2Fb'], ['to a long name', alpha, LONG_TEXT],
    ['a missing file', gone, 'New'],
  ]) {
    await ask.post(`rename ${name}`, rename, `file_id=${id}&name=${value}`)
  }
  await ask.get('list after renames', list(scratch))

  for (const [name, ids, parent] of [
    ['a folder', alpha, beta], ['a folder to where it is', alpha, beta], ['a missing file', gone, beta],
    ['a file and a missing one', `${subtitle},${gone}`, scratch], ['a file into a missing folder', alpha, gone],
    ['a file into a file', alpha, video],
  ]) {
    await ask.post(`move ${name}`, move, `file_ids=${ids}&parent_id=${parent}`)
  }
  await ask.get('list where the folder went', list(beta))
  await ask.get('list where the folder was', list(scratch))
  await ask.get('details of a moved folder', `/v2/files/${alpha}`)
  await ask.get('breadcrumbs of a moved folder', `${list(alpha)}&breadcrumbs=1`)
  // Beta is still there, and the lists by date below have both.
  await ask.nextSecond()
  const second = await ask.create('create a second Gamma', scratch, 'Scratch/Gamma')
  await ask.post('move to a name that exists', move, `file_ids=${second}&parent_id=${beta}`)

  await ask.nextSecond()
  await ask.create('create a folder with a number', scratch, 'Scratch/z10')
  await ask.nextSecond()
  await ask.create('create a folder with less', scratch, 'Scratch/z9')
  for (const sort of ask.values('files.set-sort-by', 'sort_by')) {
    await ask.post(`sort by ${sort}`, '/v2/files/set-sort-by', `file_id=${scratch}&sort_by=${sort}`)
    await ask.get(`list sorted by ${sort}`, list(scratch))
    await ask.get(`list + sort_by=${sort}`, `${list(films)}&sort_by=${sort}`)
  }
  for (const [name, id] of [['a file', subtitle], ['a missing folder', gone]]) {
    await ask.post(`sort ${name}`, '/v2/files/set-sort-by', `file_id=${id}&sort_by=NAME_ASC`)
  }
  await ask.post('move the file back', move, `file_ids=${subtitle}&parent_id=${films}`)

  for (const flag of [...FLAG_VALUES.map((value) => `watched=${value}`), undefined]) {
    const name = flag ?? 'nothing'
    await ask.post(`watch status with ${name}`, watch, `file_ids=${video}${flag === undefined ? '' : `&${flag}`}`)
    await ask.get(`position after ${name}`, file(video, 'start-from'))
  }
  await ask.post('save a position to keep', file(video, 'start-from/set'), 'time=42')
  for (const [name, watched] of [['watched', 'true'], ['unwatched', '']]) {
    await ask.post(`mark a video with a position as ${name}`, watch, `file_ids=${video}&watched=${watched}`)
    await ask.get(`position of a video that is ${name}`, file(video, 'start-from'))
  }
  for (const [name, id] of [['a folder', films], ['a text file', subtitle], ['a missing file', gone]]) {
    await ask.post(`watch status of ${name}`, watch, `file_ids=${id}&watched=true`)
  }
  await ask.get('list after a watched folder', list(films))
  await ask.post('clear the watch status', watch, `file_ids=${video}&watched=`)

  await ask.post('delete a folder with files', FOR_GOOD, `file_ids=${scratch}`)
  await ask.get('a file of a deleted folder', `/v2/files/${beta}`)
}

/** Each file has the content of a sample. */
async function uploads(ask) {
  const [video, missing] = [VIDEO, MISSING].map((name) => ask.side.id(name))
  const scratch = await ask.scratch('create a folder for uploads')
  for (const [question, folder, name] of [
    ['upload a subtitle', scratch, 'new.srt'], ['upload a text', scratch, 'new.txt'],
    ['upload an unknown type', scratch, 'new.putemu'], ['upload without an extension', scratch, 'new'],
    ['upload into a missing folder', missing, 'new.srt'], ['upload into a file', video, 'new.srt'],
    ['upload to a taken name', scratch, 'new.srt'],
  ]) {
    await ask.upload(question, folder, name)
  }
  await ask.tus(scratch, 'tus.txt')
  await ask.post('delete the uploads', FOR_GOOD, `file_ids=${scratch}`)
}

/** These only read. A real transfer would download something. */
async function transfers(ask) {
  await ask.get('number of transfers', '/v2/transfers/count')
  await ask.get('transfers', '/v2/transfers/list')
  await ask.get('a page of transfers', '/v2/transfers/list?per_page=1000')
  await ask.get('a missing transfer', '/v2/transfers/1')
  await ask.get('videos on their way to MP4', '/v2/mp4/queue')
}

async function trash(ask) {
  const scratch = await ask.scratch('create a folder to delete from')
  const one = await ask.create('create One', scratch, 'Scratch/One')
  const below = await ask.create('create Below', one, 'Scratch/One/Below')
  const entries = '/v2/trash/list?per_page=1000'
  const ids = `file_ids=${one}`

  await ask.post('move to the trash', '/v2/files/delete', ids)
  await ask.get('trash', entries)
  await ask.get('details of a file in the trash', `/v2/files/${one}`)
  await ask.get('list a folder in the trash', list(one))
  await ask.post('restore', '/v2/trash/restore', ids)
  await ask.waitFor(below)
  await ask.get('trash after a restore', entries)
  await ask.get('details of a restored folder', `/v2/files/${one}`)
  await ask.get('details of what is below it', `/v2/files/${below}`)

  await ask.post('move One away', '/v2/files/delete', ids)
  const other = await ask.create('create another One', scratch, 'Scratch/Other')
  await ask.post('give it the old name', '/v2/files/rename', `file_id=${other}&name=One`)
  await ask.nextSecond()
  await ask.post('restore to a taken name', '/v2/trash/restore', ids)
  await ask.waitFor(below)
  await ask.get('list after that restore', list(scratch))
  await ask.post('delete the other One', FOR_GOOD, `file_ids=${other}`)

  await ask.post('move to the trash again', '/v2/files/delete', ids)
  await ask.post('delete from the trash', '/v2/trash/delete', ids)
  await ask.post('restore what is gone', '/v2/trash/restore', ids)
  await ask.post('delete what is gone', '/v2/trash/delete', ids)

  await ask.post('delete a missing file', '/v2/files/delete', ids)
  for (const value of FLAG_VALUES) {
    for (const flag of ['partial_delete', 'skip_nonexistents', 'skip_owner_check']) {
      await ask.post(`delete a missing file + ${flag}=${value}`, `/v2/files/delete?${flag}=${value}`, ids)
      const two = await ask.create(`create Two for ${flag}=${value}`, scratch, 'Scratch/Two')
      await ask.post(`delete + ${flag}=${value}`, `${FOR_GOOD}&${flag}=${value}`, `file_ids=${two}`)
    }
    const two = await ask.create(`create Two for ${value}`, scratch, 'Scratch/Two')
    await ask.post(`delete + skip_trash=${value}`, `/v2/files/delete?skip_trash=${value}`, `file_ids=${two}`)
    await ask.post(`delete from the trash after skip_trash=${value}`, '/v2/trash/delete', `file_ids=${two}`)
  }
  await ask.post('a wrong trash cursor', '/v2/trash/list/continue', 'cursor=zzz')
  await ask.post('delete the folder at the end', FOR_GOOD, `file_ids=${scratch}`)
}

async function history(ask) {
  await ask.get('history', '/v2/events/list?per_page=1000')
  await ask.get('history before the start', '/v2/events/list?before=1')
  await ask.get('history without a size', '/v2/events/list')
}

async function sharing(ask) {
  await ask.get('friends', '/v2/friends/list')
  await ask.get('friend requests', '/v2/friends/waiting-requests')
  await ask.get('number of friend requests', '/v2/friends/waiting-requests-count')
  await ask.get('shared files', '/v2/files/shared')
  await ask.get('public links', '/v2/public_share/list')
}

export const AREAS = [auth, account, files, playback, organize, uploads, transfers, trash, history, sharing]

/** Asks one side everything. */
export async function journey(side, operations) {
  await makeMissing(side)
  const ask = new Questions(side, operations)
  for (const area of AREAS) await area(ask)
  return ask.asked
}
