#!/usr/bin/env node
// Points every tsrs crate at another commit of the fork. Usage: node tools/tsrs-rev.mjs <full commit hash>
import fs from "node:fs";
import path from "node:path";
import { ROOT, main, requireValue } from "./lib/cli.mjs";

main(() => {
  const rev = process.argv[2] ?? "";
  requireValue(/^[0-9a-f]{40}$/.test(rev), "name the commit by its full hash");
  const file = path.join(ROOT, "Cargo.toml");
  const text = fs.readFileSync(file, "utf8");
  const pattern = /^(tsrs_\w+ = \{ git = "[^"]+", rev = ")[0-9a-f]{40}/gm;
  requireValue(pattern.test(text), "Cargo.toml has no tsrs crates");
  fs.writeFileSync(file, text.replace(pattern, `$1${rev}`));
});
