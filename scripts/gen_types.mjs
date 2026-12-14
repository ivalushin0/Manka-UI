#!/usr/bin/env node
// Generate TypeScript types from the Rust structs (ts-rs) and normalize the
// generated imports/index. Run after changing a serialized Rust type:
//
//   node scripts/gen_types.mjs
//
// CI runs `node scripts/gen_types.mjs --check` (after cargo cache is warm) to
// prove `app/src/lib/generated` matches the Rust definitions.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const generated = path.join(root, "app/src/lib/generated");
const check = process.argv.includes("--check");

function run(args) {
  const res = spawnSync("cargo", args, {
    cwd: root,
    stdio: "inherit",
    env: process.env,
    shell: false,
  });
  if (res.error) throw res.error;
  if (res.status !== 0) process.exit(res.status ?? 1);
}

if (!check || process.env.MANKA_SKIP_CARGO !== "1") {
  run(["test", "-q", "-p", "manka-core", "export_bindings"]);
  run(["test", "-q", "-p", "manka", "--lib", "export_bindings"]);
}

fs.mkdirSync(generated, { recursive: true });
const files = fs
  .readdirSync(generated)
  .filter((f) => f.endsWith(".ts") && f !== "index.ts")
  .sort((a, b) => a.localeCompare(b));

for (const file of files) {
  const full = path.join(generated, file);
  let text = fs.readFileSync(full, "utf8");
  // ts-rs resolves `export_to` relative to the crate's src directory and
  // emits matching long relative imports for cross-crate types. All bindings
  // live in this one folder, so imports are simply siblings.
  text = text.replace(
    /from "(?:\.\.\/)+(?:app\/src\/lib\/generated\/)?([A-Za-z0-9_]+)"/g,
    'from "./$1"',
  );
  // Stable line endings for git diff on Windows.
  text = text.replace(/\r\n/g, "\n");
  fs.writeFileSync(full, text);
}

const index = files
  .map((f) => `export type { ${f.replace(/\.ts$/, "")} } from "./${f.replace(/\.ts$/, "")}";`)
  .join("\n");
fs.writeFileSync(path.join(generated, "index.ts"), `${index}\n`);

if (check) {
  const diff = spawnSync(
    "git",
    ["diff", "--exit-code", "--", "app/src/lib/generated", "app/src/lib/types.ts"],
    { cwd: root, stdio: "inherit", shell: false },
  );
  if (diff.status !== 0) {
    console.error("Generated TypeScript types are stale. Run: node scripts/gen_types.mjs");
    process.exit(diff.status ?? 1);
  }
}
console.log(`generated ${files.length} TypeScript type files`);
