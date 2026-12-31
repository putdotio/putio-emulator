// The sample files of `putemu`, and a copy of them in one folder of another account.

import { CREATE_FOLDER, FOLDER } from './guard.mjs'
import { NO_TOKEN } from './side.mjs'

export const SCRATCH = 'Scratch'
/** The name of the file that `makeMissing` deleted. */
export const MISSING = 'Missing'

export function idOf(file) {
  if (!Number.isSafeInteger(file?.id) || file.id <= 0) throw new Error('file without an id')
  return file.id
}

function nameOf(file) {
  if (typeof file.name !== 'string') throw new Error('file without a name')
  return file.name
}

const isFolder = (file) => file.file_type === 'FOLDER'

export async function children(side, folder) {
  const list = await side.json(`/v2/files/list?parent_id=${folder}&per_page=1000`)
  if (list.cursor !== null && list.cursor !== undefined) throw new Error('the folder has more than one page')
  if (!Array.isArray(list.files)) throw new Error('no file list')
  return list.files
}

/** Every file below a folder, with its path. */
export async function tree(side, folder, start = '') {
  const files = []
  for (const file of await children(side, folder)) {
    const path = start + nameOf(file)
    files.push({ path, file })
    if (isFolder(file)) files.push(...await tree(side, idOf(file), `${path}/`))
  }
  return files
}

/** Remembers every file below a folder by its path. */
export async function nameFiles(side, folder) {
  side.root = folder
  for (const { path, file } of await tree(side, folder)) side.name(idOf(file), path)
}

/** Makes a folder and deletes it for good, so a question about a missing file never names another file. */
export async function makeMissing(side) {
  if (side.root === undefined) throw new Error('there is no folder to work in')
  const folder = await createFolder(side, side.root, SCRATCH)
  ;(await side.post('/v2/files/delete?skip_trash=true', `file_ids=${folder}`)).json()
  if ((await side.get(`/v2/files/${folder}`)).status !== 404) throw new Error('a deleted folder is still there')
  side.name(folder, MISSING)
}

/** Makes one folder equal to the sample files. It changes nothing outside that folder. */
export async function copy(from, to) {
  const old = (await children(to, 0)).find((file) => file.name === FOLDER && isFolder(file))
  const root = old ? idOf(old) : await createFolder(to, 0, FOLDER)
  to.root = root
  await copyInto(from, to, root)
  await nameFiles(to, root)
}

export async function copyInto(from, to, root) {
  await copyFolder(from, to, 0, root, await check(from, to, root))
}

/** Returns the files that the copy may change or delete. */
export async function check(from, to, root) {
  const found = await tree(to, root)
  const count = strangers(contents(found), contents(await tree(from, 0)))
  if (count > 0) {
    throw new Error(`${FOLDER} holds ${count} files that this command did not make. Nothing was changed`)
  }
  return new Set(found.map(({ file }) => idOf(file)))
}

const contents = (files) => files.map(({ path, file }) => ({ path, crc32: isFolder(file) ? null : file.crc32 ?? '' }))

/** Counts what this command did not make. A second file with one path counts too. */
export function strangers(found, made) {
  const paths = new Set()
  return found.filter((file) => {
    const isKnown = made.some((one) => one.path === file.path && one.crc32 === file.crc32) || isScratch(file, made)
    const isSecond = isKnown && paths.has(file.path)
    if (isKnown) paths.add(file.path)
    return !isKnown || isSecond
  }).length
}

/** The questions make folders in `SCRATCH` and move sample files there. A run that stopped leaves them. */
function isScratch({ path, crc32 }, made) {
  return (path === SCRATCH || path.startsWith(`${SCRATCH}/`))
    && (crc32 === null || made.some((one) => one.crc32 === crc32))
}

export async function copyFolder(from, to, source, target, checked) {
  const present = new Map()
  for (const file of await children(to, target)) {
    onlyChecked(file, checked)
    present.set(nameOf(file), file)
  }
  ;(await to.post('/v2/files/set-sort-by', `file_id=${target}&sort_by=NAME_ASC`)).json()
  for (const file of await children(from, source)) {
    const name = nameOf(file)
    const old = present.get(name)
    present.delete(name)
    if (isFolder(file)) {
      const folder = old ? idOf(old) : await createFolder(to, target, name)
      await copyFolder(from, to, idOf(file), folder, checked)
    } else if (old?.crc32 !== file.crc32 || !old) {
      if (old) await remove(to, old, checked)
      const link = (await from.get(`/v2/files/${idOf(file)}/stream`)).location()
      const content = await from.send('GET', link, NO_TOKEN)
      if (content.status !== 200) throw new Error('a sample file has no content')
      ;(await to.upload(target, name, content.bytes)).json()
    }
  }
  for (const file of present.values()) await remove(to, file, checked)
}

/** A file can appear after the check. The copy must not touch it. */
function onlyChecked(file, checked) {
  if (!checked.has(idOf(file))) throw new Error(`a new file appeared in ${FOLDER}. The copy stopped`)
}

async function createFolder(side, parent, name) {
  const reply = await side.post(CREATE_FOLDER, `name=${name.replaceAll(' ', '+')}&parent_id=${parent}`)
  return idOf(reply.json().file)
}

export async function remove(side, file, checked) {
  onlyChecked(file, checked)
  if (isFolder(file)) for (const one of await tree(side, idOf(file))) onlyChecked(one.file, checked)
  ;(await side.post('/v2/files/delete?skip_trash=true', `file_ids=${idOf(file)}`)).json()
}
