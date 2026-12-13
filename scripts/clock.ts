#!/usr/bin/env bun
// Compatibility entry point for existing callers. The CLI lives in cli/.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const cli = join(import.meta.dir, "..", "cli");
const args = process.argv.slice(2);
if (!args.length || args[0] === "help" || args.includes("-h") || args.includes("--help")) {
  process.stdout.write(readFileSync(join(cli, "help.txt")));
} else {
  const installed = join(homedir(), ".local", "bin", process.platform === "win32" ? "clock.exe" : "clock");
  const command = existsSync(installed)
    ? [installed]
    : ["cargo", "run", "--quiet", "--locked", "--manifest-path", join(cli, "Cargo.toml"), "--"];
  const result = spawnSync(command[0], [...command.slice(1), ...args], { stdio: "inherit" });
  if (result.error) console.error(result.error.message);
  process.exitCode = result.status ?? 1;
}
