#!/usr/bin/env node
// Commits the tsrs crates this workspace needs, unchanged, to the branch `tsrs-upstream`. Merge that branch to update
// vendor/tsrs (docs/TSRS.md). Usage: node tools/vendor-tsrs.mjs <tsrs checkout> <commit>
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ROOT, main, requireValue, run } from "./lib/cli.mjs";

const BRANCH = "tsrs-upstream";
const FILES = ["Cargo.toml", "LICENSE", "NOTICE", "licenses", "clippy.toml", ".rustfmt.toml", "rust-toolchain.toml"];

main(() => {
  const [checkout, name] = process.argv.slice(2);
  requireValue(checkout && name, "usage: node tools/vendor-tsrs.mjs <tsrs checkout> <commit>");
  const options = { cwd: ROOT, maxBuffer: 1 << 30 };
  const git = (...argv) => run(["git", ...argv], options).trim();
  const tsrs = (...argv) => run(["git", "-C", path.resolve(checkout), ...argv], options).trim();
  const commit = tsrs("rev-parse", "--verify", `${name}^{commit}`);

  // The crates in Cargo.toml and those they depend on, except for tests.
  const crates = new Set(fs.readFileSync(path.join(ROOT, "Cargo.toml"), "utf8").match(/^tsrs_\w+(?= = )/gm));
  for (const crate of crates) {
    const manifest = tsrs("show", `${commit}:crates/${crate}/Cargo.toml`);
    for (const section of manifest.split(/^(?=\[)/m)) {
      if (!/^\[.*dependencies/.test(section) || /^\[.*dev-dependencies/.test(section)) continue;
      for (const [dependency] of section.matchAll(/\btsrs_\w+(?=\.workspace|\s*=|\])/g)) crates.add(dependency);
    }
  }

  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), "vendor-tsrs-"));
  try {
    const tree = path.join(temporary, "tree");
    const target = path.join(tree, "vendor/tsrs");
    fs.mkdirSync(target, { recursive: true });
    const archive = path.join(temporary, "tsrs.tar");
    const paths = [...FILES, ...[...crates].sort().map((crate) => `crates/${crate}`)];
    tsrs("archive", "--format=tar", `--output=${archive}`, commit, "--", ...paths);
    run(["tar", "-xf", archive, "-C", target], options);
    for (const crate of crates) fs.rmSync(path.join(target, "crates", crate, "tests"), { recursive: true, force: true });
    fs.writeFileSync(path.join(target, "UPSTREAM"), `https://github.com/oxc-project/tsrs ${commit}\n`);

    options.env = { ...process.env, GIT_INDEX_FILE: path.join(temporary, "index") };
    git(`--work-tree=${tree}`, "add", "--all", "--force");
    const written = git("write-tree");
    const parent = [BRANCH, `origin/${BRANCH}`]
      .map((ref) => git("for-each-ref", "--format=%(objectname)", `refs/heads/${ref}`, `refs/remotes/${ref}`))
      .find(Boolean);
    if (parent && git("rev-parse", `${parent}^{tree}`) === written) {
      console.log(`${BRANCH} already has ${commit}`);
      return;
    }
    const message = `vendor: tsrs ${commit.slice(0, 9)}`;
    const made = git("commit-tree", written, ...(parent ? ["-p", parent] : []), "-m", message);
    git("update-ref", `refs/heads/${BRANCH}`, made);
    console.log(`${BRANCH}: ${crates.size} crates of ${commit}\nNow run: git merge ${BRANCH}`);
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
});
