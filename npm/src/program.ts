import { createRequire } from "node:module";

const SYSTEMS = ["darwin-arm64", "linux-arm64", "linux-x64"];

/** Older platform packages ship only the original executable name. */
export const findProgram = (system = `${process.platform}-${process.arch}`): string => {
  if (!SYSTEMS.includes(system)) {
    throw new Error(`putemu runs on ${SYSTEMS.join(", ")} and not on ${system}.`);
  }

  const name = `@putdotio/emulator-${system}`;

  const require = createRequire(import.meta.url);
  try {
    return require.resolve(`${name}/putilator`);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "MODULE_NOT_FOUND") throw error;
  }
  try {
    return require.resolve(`${name}/putemu`);
  } catch (cause) {
    throw new Error(`${name} is missing. Install the optional dependencies too.`, { cause });
  }
};
