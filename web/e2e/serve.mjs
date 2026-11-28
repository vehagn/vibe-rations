// Serves web/dist as production does (web/sws.toml), for the tests and for looking at the page
// where neither Docker nor static-web-server is at hand:
//
//   node web/e2e/serve.mjs [--root web/dist] [--port 8088] [--plain]
//
// --port 0 takes a free port and prints it; --plain leaves out the cross-origin isolation
// headers, so the page runs as a host without them would serve it, on one thread.

import { createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const here = fileURLToPath(new URL(".", import.meta.url));
export const DIST = resolve(here, "../dist");

// Browsers refuse modules and streamed WebAssembly with any other types; with nosniff they
// don't guess.
const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".wasm": "application/wasm",
  ".toml": "text/plain; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

/// Starts serving `root`; resolves to the server and its URL once it listens.
export function serve({ root = DIST, port = 0, plain = false, host = "127.0.0.1" } = {}) {
  root = resolve(root);
  const headers = {
    // web/sws.toml's: the threaded build needs SharedArrayBuffer, so cross-origin isolation.
    ...(plain ? {} : { "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp" }),
    "Cache-Control": "no-cache",
    "X-Content-Type-Options": "nosniff",
  };
  const server = createServer(async (request, response) => {
    const answer = (status, type, body) => {
      response.writeHead(status, { ...headers, "Content-Type": type });
      response.end(request.method === "HEAD" ? undefined : body);
    };
    if (request.method !== "GET" && request.method !== "HEAD") return answer(405, "text/plain", "405\n");
    let path;
    try {
      path = decodeURIComponent(new URL(request.url, "http://x").pathname);
    } catch {
      return answer(400, "text/plain", "400\n");
    }
    // static-web-server's probe endpoint.
    if (path === "/health") return answer(200, "text/plain", "");
    let file = resolve(join(root, path));
    if (file !== root && !file.startsWith(root + sep)) return answer(404, "text/plain", "404\n");
    try {
      if ((await stat(file)).isDirectory()) file = join(file, "index.html");
      const { size } = await stat(file);
      response.writeHead(200, {
        ...headers,
        "Content-Type": TYPES[extname(file)] ?? "application/octet-stream",
        "Content-Length": size,
      });
      if (request.method === "HEAD") return response.end();
      createReadStream(file)
        .on("error", () => response.destroy())
        .pipe(response);
    } catch {
      answer(404, "text/plain", "404\n");
    }
  });
  return new Promise((done, failed) => {
    server.once("error", failed);
    server.listen(port, host, () => {
      server.off("error", failed);
      done({ server, url: `http://${host}:${server.address().port}/` });
    });
  });
}

// Run as a program, not imported (by the tests).
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { values } = parseArgs({
    options: {
      root: { type: "string", default: DIST },
      port: { type: "string", default: "8088" },
      plain: { type: "boolean", default: false },
    },
  });
  const { url } = await serve({ root: values.root, port: Number(values.port), plain: values.plain });
  console.log(`serving ${resolve(values.root)} at ${url}${values.plain ? " (not isolated)" : ""}`);
}
