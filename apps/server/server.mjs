import { createServer } from "node:http";

export function createAppServer() {
  return createServer((request, response) => {
    const path = request.url?.split("?", 1)[0];
    const method = request.method;
    const reply = (status, body, headers = {}) => {
      response.writeHead(status, {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        ...headers,
      });
      response.end(method === "HEAD" ? undefined : JSON.stringify(body));
    };
    if (path !== "/healthz") return reply(404, { error: "not_found" });
    if (method !== "GET" && method !== "HEAD") {
      return reply(405, { error: "method_not_allowed" }, { Allow: "GET, HEAD" });
    }
    reply(200, { status: "ok" });
  });
}

if (import.meta.main) {
  const host = process.env.HOST || "127.0.0.1";
  const port = Number(process.env.PORT ?? "8787");
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    console.error("PORT must be an integer from 1 to 65535.");
    process.exitCode = 1;
  } else {
    const server = createAppServer();
    server.once("error", (error) => {
      console.error(error.message);
      process.exitCode = 1;
    });
    server.listen(port, host, () => console.log(`Little Days API listening on ${host}:${port}`));
    for (const signal of ["SIGINT", "SIGTERM"]) {
      process.once(signal, () => server.close());
    }
  }
}
