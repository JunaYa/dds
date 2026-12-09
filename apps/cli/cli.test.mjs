import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import manifest from "./package.json" with { type: "json" };

const cli = fileURLToPath(new URL("./cli.mjs", import.meta.url));
const run = (...args) => promisify(execFile)(process.execPath, [cli, ...args]);

test("prints help and the packaged version", async () => {
  assert.match((await run("--help")).stdout, /status \[--server URL\]/);
  assert.equal((await run("--version")).stdout.trim(), manifest.version);
});

test("checks the server response and reports unsuccessful requests", async (t) => {
  const server = createServer((request, response) => {
    if (request.url === "/healthz") return response.end('{"status":"ok"}');
    response.writeHead(503).end();
  }).listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve())));
  const origin = `http://127.0.0.1:${server.address().port}`;

  assert.equal((await run("status", "--server", origin)).stdout.trim(), `Server is healthy: ${origin}`);
  await assert.rejects(run("status", "--server", `${origin}/maintenance`), { code: 1, stderr: /HTTP 503/ });
  await assert.rejects(run("typo"), { code: 1, stderr: /Unknown command/ });
});
