import { execSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

// 1. Build the Svelte frontend bundle
execSync("npm --prefix app run build", { cwd: root, stdio: "inherit" });

// 2. Build the standalone headless Windows service binary (`manka-hubd.exe`)
//    and stage it next to hooks.nsh so NSIS installs it alongside `manka.exe`.
if (process.platform === "win32") {
  execSync("cargo build --release -p manka-hubd", { cwd: root, stdio: "inherit" });
  const targetDir = process.env.CARGO_TARGET_DIR || path.join(root, "target");
  const built = path.join(targetDir, "release", "manka-hubd.exe");
  const staged = path.join(root, "src-tauri", "nsis", "manka-hubd.exe");
  if (!fs.existsSync(built)) {
    throw new Error(`Expected manka-hubd binary at ${built}`);
  }
  fs.copyFileSync(built, staged);
  console.log(`Staged ${built} -> ${staged}`);
}
