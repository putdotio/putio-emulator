import { fileURLToPath } from "node:url";

const SYSTEMS = ["darwin-arm64", "linux-arm64", "linux-x64"];

/** The program for this system. The package has one for each. */
export const findProgram = (system = `${process.platform}-${process.arch}`): string => {
  if (!SYSTEMS.includes(system)) {
    throw new Error(`putilator runs on ${SYSTEMS.join(", ")} and not on ${system}.`);
  }

  return fileURLToPath(new URL(`../programs/${system}/putilator`, import.meta.url));
};
