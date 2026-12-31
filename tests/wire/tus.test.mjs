// Runs every scenario against a program that is already built. See README.md.

import { test } from "node:test";

import { executable, run } from "./program.mjs";
import { scenarios } from "./scenarios.mjs";

const program = executable(process.env);

for (const [name, scenario] of Object.entries(scenarios)) {
  test(name, { timeout: 120_000 }, () => run([program], scenario));
}
