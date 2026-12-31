// `node capture/main.mjs PUTEMU FOLDER` asks two local emulators every question and writes one file
// for each. It has no way to reach put.io and reads no token: that is live.mjs.

import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { journey } from './areas.mjs'
import { captureText } from './file.mjs'
import { copy, nameFiles } from './fixture.mjs'
import { Putemu } from './putemu.mjs'
import { Side } from './side.mjs'

/**
 * The stand-in works in a folder of an account with other files, as a run on put.io does. Its file
 * has the side `live` and the origin `synthetic`: it is an emulator too, so it proves nothing live.
 */
export async function capture(program) {
  const started = []
  const start = async () => {
    const putemu = await Putemu.start(program)
    started.push(putemu)
    return putemu
  }
  try {
    const standIn = await start()
    const other = await Side.open(standIn)
    await copy(await Side.open(await start()), other)
    const putemu = await start()
    const ours = await Side.open(putemu)
    await nameFiles(ours, 0)

    const operations = await putemu.lines('operations')
    const askedOther = await journey(other, operations)
    const asked = await journey(ours, operations)
    return {
      live: captureText('live', other, askedOther),
      putemu: captureText('putemu', ours, asked, operations, await putemu.lines('log')),
      count: asked.length,
    }
  } finally {
    await Promise.all(started.map((putemu) => putemu.stop()))
  }
}

async function main(args) {
  if (args.length !== 2) {
    console.error('Usage: node capture/main.mjs PUTEMU FOLDER\n\n  PUTEMU is the absolute path of the program. FOLDER gets live.json and putemu.json')
    return 2
  }
  try {
    const [program, folder] = args
    const { live, putemu, count } = await capture(program)
    mkdirSync(folder, { recursive: true })
    // It never replaces a file, so an older capture stays.
    for (const [name, text] of [['live.json', live], ['putemu.json', putemu]]) {
      writeFileSync(join(folder, name), text, { flag: 'wx', mode: 0o600 })
    }
    console.log(`${count} questions to two local emulators. This proves nothing about put.io itself`)
    return 0
  } catch (error) {
    console.error(`capture: ${error.message}`)
    return 1
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) process.exitCode = await main(process.argv.slice(2))
