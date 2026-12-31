import { createRequire } from "node:module";

const SYSTEMS = ["darwin-arm64", "linux-arm64", "linux-x64"];

/** The program in the package of this system. */
export const findProgram = (system = `${process.platform}-${process.arch}`): string => {
  if (!SYSTEMS.includes(system)) {
    throw new Error(`putilator runs on ${SYSTEMS.join(", ")} and not on ${system}.`);
  }

  const name = `@putdotio/emulator-${system}`;

  const require = createRequire(import.meta.url);
  try {
    return require.resolve(`${name}/putilator`);
  } catch (cause) {
    throw new Error(`${name} is missing. Install the optional dependencies too.`, { cause });
  }
};
