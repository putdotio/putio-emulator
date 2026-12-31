// Makes the public release of putilator. Only the workflow publishes it. Works offline.
import { resolve } from 'node:path'

import { USAGE, run } from './tasks.mjs'

try {
  const printed = run(resolve(import.meta.dirname, '../..'), process.argv.slice(2))
  if (printed === undefined) {
    console.error(USAGE)
    process.exitCode = 2
  } else {
    process.stdout.write(printed)
  }
} catch (error) {
  console.error(`release: ${error.message}`)
  process.exitCode = 1
}
