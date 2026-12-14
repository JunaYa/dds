import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const identifier = process.env.LITTLE_DAYS_IOS_BUNDLE_ID;
const team = process.env.APPLE_DEVELOPMENT_TEAM;
if (!identifier || !/^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/i.test(identifier)) {
  throw new Error("Set LITTLE_DAYS_IOS_BUNDLE_ID to the registered App Store Bundle ID.");
}
if (!team || !/^[A-Z0-9]{10}$/.test(team)) {
  throw new Error("Set APPLE_DEVELOPMENT_TEAM to the Apple Developer Team ID.");
}

const cli = createRequire(import.meta.url).resolve("@tauri-apps/cli/tauri.js");
const directory = mkdtempSync(join(tmpdir(), "little-days-store-"));
try {
  const config = join(directory, "Store.xcconfig");
  // Tauri updates the main target. Xcode uses the same ID for the extension and App Group.
  writeFileSync(config, `DDS_APP_IDENTIFIER = ${identifier}\nDEVELOPMENT_TEAM = ${team}\n`);
  const result = spawnSync(process.execPath, [
    cli, "ios", "build", "--ci", "--export-method", "app-store-connect",
    "--config", JSON.stringify({ identifier }),
  ], {
    cwd: fileURLToPath(new URL("..", import.meta.url)),
    env: { ...process.env, XCODE_XCCONFIG_FILE: config },
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
} finally {
  rmSync(directory, { recursive: true, force: true });
}
