#!/usr/bin/env node

import { parseArgs } from "node:util";
import manifest from "./package.json" with { type: "json" };

const help = `Usage: little-days <command>

  status [--server URL]   Check a Little Days server
  --version              Print the CLI version
  --help                 Show this help

Server defaults to LITTLE_DAYS_SERVER_URL or http://127.0.0.1:8787.`;

async function run(args) {
  if (!args.length || (args.length === 1 && ["--help", "-h"].includes(args[0]))) {
    console.log(help);
    return;
  }
  if (args.length === 1 && ["--version", "-v"].includes(args[0])) {
    console.log(manifest.version);
    return;
  }
  const [command, ...options] = args;
  if (command !== "status") throw new Error(`Unknown command: ${command}. Use --help for usage.`);

  const { values } = parseArgs({ args: options, options: { server: { type: "string" } } });
  const url = new URL(values.server ?? process.env.LITTLE_DAYS_SERVER_URL ?? "http://127.0.0.1:8787");
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
    throw new Error("Server URL must use HTTP or HTTPS without credentials, query, or fragment.");
  }
  url.pathname = url.pathname.replace(/\/+$/, "") + "/healthz";
  const result = await fetch(url, { signal: AbortSignal.timeout(5000), redirect: "error" });
  if (!result.ok) {
    await result.body?.cancel();
    throw new Error(`Server returned HTTP ${result.status}.`);
  }
  const health = await result.json();
  if (health?.status !== "ok") throw new Error("Server did not return a Little Days health response.");
  console.log(`Server is healthy: ${url.origin}`);
}

try {
  await run(process.argv.slice(2));
} catch (error) {
  console.error(`little-days: ${error.message}`);
  process.exitCode = 1;
}
