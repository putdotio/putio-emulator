#!/usr/bin/env node
import { spawn } from "node:child_process";
import { constants } from "node:os";

import { findProgram } from "./program.ts";

const fail = (error: Error) => {
  console.error(`putemu: ${error.message}`);
  process.exitCode = 1;
};

try {
  const child = spawn(findProgram(), process.argv.slice(2), { stdio: "inherit" });

  for (const signal of ["SIGHUP", "SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => child.kill(signal));
  }

  child.on("error", fail);
  child.on("exit", (code, signal) => {
    process.exitCode = code ?? 128 + constants.signals[signal ?? "SIGTERM"];
  });
} catch (error) {
  fail(error as Error);
}
