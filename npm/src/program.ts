import { createRequire } from "node:module";

const SYSTEMS = ["darwin-arm64", "linux-arm64", "linux-x64"];

/** Finds the `putemu` that npm installed for this system. */
export const findProgram = (system = `${process.platform}-${process.arch}`): string => {
  if (!SYSTEMS.includes(system)) {
    throw new Error(`putemu runs on ${SYSTEMS.join(", ")} and not on ${system}.`);
  }

  const name = `@putdotio/emulator-${system}`;

  try {
    return createRequire(import.meta.url).resolve(`${name}/putemu`);
  } catch (cause) {
    throw new Error(`${name} is missing. Install the optional dependencies too.`, { cause });
  }
};
