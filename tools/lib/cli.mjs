import fs from "node:fs";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { parseArgs } from "node:util";

export const ROOT = fileURLToPath(new URL("../../", import.meta.url));
export const json = (file) => JSON.parse(fs.readFileSync(file, "utf8"));

export function requireValue(ok, message) {
  if (!ok) throw new Error(message);
}

/** The options in the command line; `spec` has their defaults. */
export function args(description, spec) {
  const options = { help: { type: "boolean", short: "h" } };
  for (const [key, value] of Object.entries(spec)) options[key] = { type: "string", default: value };
  const { values } = parseArgs({ options });
  if (values.help) {
    const lines = Object.entries(spec).map(([key, value]) => `  --${key} <value> (default: ${value})`);
    console.log(`${description}\n\nOptions:\n${lines.join("\n")}`);
    process.exit(0);
  }
  return values;
}

export function run(argv, options = {}) {
  const result = spawnSync(argv[0], argv.slice(1), { encoding: "utf8", ...options });
  if (result.error) throw result.error;
  requireValue(result.status === 0, `${argv.join(" ")} exited ${result.status}\n${result.stderr ?? ""}`);
  return result.stdout ?? "";
}

export function main(action) {
  Promise.resolve()
    .then(action)
    .catch((error) => {
      console.error(error.message);
      process.exitCode = 1;
    });
}
