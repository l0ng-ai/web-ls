#!/usr/bin/env node
// Packages editors/vscode with the web-ls binary for one platform.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ROOT, args, json, main, requireValue, run } from "./lib/cli.mjs";
main(() => {
    const values = args("Package the VS Code extension with a web-ls binary.", {
        binary: path.join(ROOT, "target/release", process.platform === "win32" ? "web-ls.exe" : "web-ls"),
        target: `${process.platform}-${process.arch}`,
        out: path.join(ROOT, "target"),
    });
    requireValue(
        fs.existsSync(values.binary),
        `${values.binary} does not exist; build it with cargo build --release -p web_cli`,
    );
    const { version } = json(path.join(ROOT, "editors/vscode/package.json"));
    const file = path.resolve(values.out, `web-ls-${values.target}-${version}.vsix`);
    const staging = fs.mkdtempSync(path.join(os.tmpdir(), "web-ls-vsix-"));
    try {
        fs.cpSync(path.join(ROOT, "editors/vscode"), staging, {
            recursive: true,
            filter: (source) => path.basename(source) !== "node_modules",
        });
        for (const name of ["LICENSE", "NOTICE"]) fs.copyFileSync(path.join(ROOT, name), path.join(staging, name));
        const binary = path.join(staging, "server", path.basename(values.binary));
        fs.mkdirSync(path.dirname(binary));
        fs.copyFileSync(values.binary, binary);
        fs.chmodSync(binary, 0o755);
        const options = { cwd: staging, stdio: "inherit" };
        run(["npm", "install", "--omit=dev", "--ignore-scripts", "--no-audit", "--no-fund"], options);
        run(["npx", "--yes", "@vscode/vsce@4", "package", "--target", values.target, "--out", file], options);
    } finally {
        fs.rmSync(staging, { recursive: true, force: true });
    }
    console.log(file);
});
