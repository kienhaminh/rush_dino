import assert from "node:assert/strict";
import { createServer, request as httpRequest } from "node:http";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { createHash, createHmac } from "node:crypto";

import { startGateway } from "./server.mjs";

// Gateway contracts and distinct regressions:
// - HTTP static delivery/security headers: catches public-root wiring and accidental credential-file exposure.
// - Signed proxy transport: catches byte, pathname/query, status, and streaming regressions Rust helper tests cannot see.
// - Browser boundary: catches foreign Host/Origin, cross-site fetch, encoded-path traversal, and non-loopback SSRF.
// - Request limit: catches unbounded proxy buffering before the backend sees an oversized body.
// startGateway is the production startup entry point; tests use ephemeral loopback ports and disposable homes.

const liveServers = new Set();

after(async () => {
  await Promise.all([...liveServers].map(closeServer));
});

async function closeServer(server) {
  if (!server?.listening) return;
  await new Promise((resolve, reject) => {
    server.close((error) => (error ? reject(error) : resolve()));
  });
  liveServers.delete(server);
}

async function listen(server) {
  liveServers.add(server);
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  return server;
}

function baseUrl(server) {
  const { port } = server.address();
  return `http://127.0.0.1:${port}`;
}

async function readRequestBody(request) {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  return Buffer.concat(chunks);
}

async function fixture(
  t,
  {
    credentialSecret,
    credentialTail = "",
    envSecret,
    devOrigin,
    upstreamHandler,
  } = {},
) {
  const home = await mkdtemp(join(tmpdir(), "rushdino-web-gateway-"));
  const publicDir = join(home, "public");
  await mkdir(publicDir);
  await writeFile(
    join(publicDir, "index.html"),
    "<!doctype html><title>gateway fixture</title>",
  );
  await writeFile(
    join(publicDir, "app.js"),
    "globalThis.gatewayFixture = true;",
  );
  if (credentialSecret !== undefined) {
    await writeFile(
      join(home, "credentials.toml"),
      `api_secret = ${JSON.stringify(credentialSecret)}\n${credentialTail}`,
    );
  }

  const upstream = createServer((request, response) => {
    void (async () => {
      await upstreamHandler?.(request, response);
      if (!response.writableEnded && !response.headersSent) {
        response.writeHead(200, { "content-type": "application/json" });
        response.end('{"ok":true}');
      }
    })().catch((error) => {
      response.destroy(error);
    });
  });
  await listen(upstream);

  const env = {
    RUSHDINO_HOME: home,
    RUSHDINO_SERVER_URL: baseUrl(upstream),
    RUSHDINO_WEB_PORT: "0",
  };
  if (envSecret !== undefined) env.RUSHDINO_API_SECRET = envSecret;
  if (devOrigin !== undefined) env.RUSHDINO_WEB_DEV_ORIGIN = devOrigin;
  const gateway = await startGateway({ env, staticDir: publicDir });
  liveServers.add(gateway);

  t.after(async () => {
    await Promise.all([closeServer(gateway), closeServer(upstream)]);
    await rm(home, { recursive: true, force: true });
  });

  return { home, publicDir, upstream, gateway, url: baseUrl(gateway) };
}

function expectedSignature(secret, method, path, body, timestamp, nonce) {
  const key =
    /^[\da-f]+$/i.test(secret) && secret.length % 2 === 0
      ? Buffer.from(secret, "hex")
      : Buffer.from(secret, "utf8");
  const bodyHash = createHash("sha256").update(body).digest("hex");
  const canonical = `${timestamp}:${nonce}:${method}:${path}:${bodyHash}`;
  return createHmac("sha256", key).update(canonical).digest("base64url");
}

test("serves static assets over HTTP with browser protections and keeps runtime credentials private", async (t) => {
  const secret = "this-secret-must-never-appear-in-a-response";
  const { url } = await fixture(t, { credentialSecret: secret });

  const html = await fetch(`${url}/`);
  assert.equal(html.status, 200);
  assert.match(html.headers.get("content-type"), /^text\/html/);
  assert.equal(html.headers.get("cache-control"), "no-store");
  assert.equal(html.headers.get("x-content-type-options"), "nosniff");
  assert.match(
    html.headers.get("content-security-policy"),
    /default-src 'self'/,
  );
  assert.doesNotMatch(await html.text(), new RegExp(secret));

  const asset = await fetch(`${url}/app.js`);
  assert.equal(asset.status, 200);
  assert.match(asset.headers.get("content-type"), /javascript/);
  assert.equal(await asset.text(), "globalThis.gatewayFixture = true;");

  const credentialPath = await fetch(`${url}/credentials.toml`);
  assert.equal(credentialPath.status, 404);
  assert.doesNotMatch(await credentialPath.text(), new RegExp(secret));
});

test("loads only public OpenUI assets from an opaque iframe without granting backend access", async (t) => {
  let proxied = 0;
  const { url, publicDir } = await fixture(t, {
    envSecret: "panel-fixture-secret",
    upstreamHandler: async () => {
      proxied += 1;
    },
  });
  await mkdir(join(publicDir, "openui", "assets"), { recursive: true });
  await writeFile(
    join(publicDir, "openui", "panel.html"),
    "<!doctype html><title>Panel</title>",
  );
  await writeFile(
    join(publicDir, "openui", "assets", "panel.js"),
    "globalThis.panel = true;",
  );
  const panel = await fetch(`${url}/openui/panel.html`);
  assert.equal(panel.status, 200);
  assert.match(
    panel.headers.get("content-security-policy"),
    /frame-ancestors 'self'/,
  );
  assert.match(
    panel.headers.get("content-security-policy"),
    /connect-src 'none'/,
  );
  assert.match(
    panel.headers.get("content-security-policy"),
    /worker-src blob:/,
  );
  assert.notEqual(panel.headers.get("x-frame-options"), "DENY");
  const opaque = { origin: "null", "sec-fetch-site": "cross-site" };
  const script = await fetch(`${url}/openui/assets/panel.js`, {
    headers: opaque,
  });
  assert.equal(script.status, 200);
  assert.equal(await script.text(), "globalThis.panel = true;");
  for (const path of [
    "/",
    "/app.js",
    "/api/conversations/desktop",
    "/openui/assets/config.toml",
  ]) {
    const denied = await fetch(`${url}${path}`, { headers: opaque });
    assert.equal(denied.status, 403, path);
  }
  const write = await fetch(`${url}/api/runs`, {
    method: "POST",
    headers: opaque,
    body: "{}",
  });
  assert.equal(write.status, 403);
  const foreign = await fetch(`${url}/openui/panel.html`, {
    headers: {
      origin: "https://foreign.example",
      "sec-fetch-site": "cross-site",
    },
  });
  assert.equal(foreign.status, 403);
  assert.equal(proxied, 0, "opaque requests must never reach the signed proxy");
});

test("forwards exact body bytes and query while signing the backend pathname, then preserves status and response stream", async (t) => {
  const secret = "7365637265742d6b6579";
  let forwarded;
  let upstreamFinished = false;
  const { url } = await fixture(t, {
    envSecret: secret,
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      forwarded = {
        method: request.method,
        url: request.url,
        body,
        authorization: request.headers.authorization,
      };
      response.writeHead(207, {
        "content-type": "text/plain",
        "x-upstream-result": "retained",
        "cache-control": "public",
        "content-security-policy": "default-src *",
        "x-content-type-options": "none",
        "access-control-allow-origin": "*",
      });
      response.write("first-chunk:");
      setTimeout(() => {
        upstreamFinished = true;
        response.end("second-chunk");
      }, 120);
    },
  });

  const body = Buffer.from('{"message":"byte exact","unicode":"☃"}', "utf8");
  const query = "?mode=chat&tag=a&tag=b%20c";
  const response = await fetch(`${url}/api/chat${query}`, {
    method: "POST",
    headers: {
      authorization: "HMAC-SHA256 browser-supplied-value",
      origin: url,
      "content-type": "application/json",
    },
    body,
  });
  assert.equal(response.status, 207);
  assert.equal(response.headers.get("x-upstream-result"), "retained");
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.match(
    response.headers.get("content-security-policy"),
    /default-src 'self'/,
  );
  assert.equal(response.headers.get("x-content-type-options"), "nosniff");
  assert.equal(response.headers.get("access-control-allow-origin"), null);
  assert.equal(forwarded.method, "POST");
  assert.equal(forwarded.url, `/api/chat${query}`);
  assert.deepEqual(forwarded.body, body);

  const authorization =
    /^HMAC-SHA256 (\d+)\.([a-f\d]{32})\.([A-Za-z\d_-]+)$/.exec(
      forwarded.authorization ?? "",
    );
  assert.ok(
    authorization,
    "gateway should replace browser auth with a fresh HMAC token",
  );
  const [, timestamp, nonce, signature] = authorization;
  assert.equal(
    signature,
    expectedSignature(secret, "POST", "/api/chat", body, timestamp, nonce),
  );

  const reader = response.body.getReader();
  const first = await reader.read();
  assert.equal(new TextDecoder().decode(first.value), "first-chunk:");
  assert.equal(
    upstreamFinished,
    false,
    "the first response chunk must reach the browser before upstream completion",
  );
  const second = await reader.read();
  assert.equal(new TextDecoder().decode(second.value), "second-chunk");
  assert.equal((await reader.read()).done, true);
  assert.equal(upstreamFinished, true);

  const deletionBody = Buffer.from('{"expectedVersion":34}', "utf8");
  const deletion = await fetch(`${url}/api/workflows/test-workflow`, {
    method: "DELETE",
    headers: { origin: url, "content-type": "application/json" },
    body: deletionBody,
  });
  assert.equal(deletion.status, 207);
  assert.equal(forwarded.method, "DELETE");
  assert.deepEqual(forwarded.body, deletionBody);
  const deletionAuthorization =
    /^HMAC-SHA256 (\d+)\.([a-f\d]{32})\.([A-Za-z\d_-]+)$/.exec(
      forwarded.authorization ?? "",
    );
  assert.ok(deletionAuthorization);
  assert.equal(
    deletionAuthorization[3],
    expectedSignature(
      secret,
      "DELETE",
      "/api/workflows/test-workflow",
      forwarded.body,
      deletionAuthorization[1],
      deletionAuthorization[2],
    ),
  );
  assert.equal(await deletion.text(), "first-chunk:second-chunk");
});

test("loads only the top-level api_secret from the explicitly selected runtime home", async (t) => {
  const secret = "raw # credential secret";
  let forwardedAuthorization;
  const { url } = await fixture(t, {
    credentialSecret: secret,
    credentialTail: '\n[profiles]\napi_secret = "wrong section value"\n',
    upstreamHandler: async (request, response) => {
      forwardedAuthorization = request.headers.authorization;
      await readRequestBody(request);
      response.writeHead(204);
      response.end();
    },
  });
  const response = await fetch(`${url}/api/ping`, {
    method: "POST",
    headers: { origin: url, "content-type": "application/json" },
    body: "{}",
  });
  assert.equal(response.status, 204);

  const authorization =
    /^HMAC-SHA256 (\d+)\.([a-f\d]{32})\.([A-Za-z\d_-]+)$/.exec(
      forwardedAuthorization ?? "",
    );
  assert.ok(
    authorization,
    "the explicit runtime home secret should be used for HMAC",
  );
  const [, timestamp, nonce, signature] = authorization;
  assert.equal(
    signature,
    expectedSignature(
      secret,
      "POST",
      "/api/ping",
      Buffer.from("{}"),
      timestamp,
      nonce,
    ),
  );
});

test("accepts a configured loopback Vite origin only for its same-origin proxied requests", async (t) => {
  let forwardedAuthorization;
  const devOrigin = "http://127.0.0.1:5173";
  const { url } = await fixture(t, {
    devOrigin,
    upstreamHandler: async (request, response) => {
      forwardedAuthorization = request.headers.authorization;
      await readRequestBody(request);
      response.writeHead(204);
      response.end();
    },
  });
  for (const origin of [devOrigin, "http://localhost:5173"]) {
    const response = await fetch(`${url}/api/config`, {
      method: "PATCH",
      headers: {
        origin,
        "sec-fetch-site": "same-origin",
        "content-type": "application/json",
      },
      body: JSON.stringify({
        chat_model_choice: { profile_id: "example", model: "example-model" },
      }),
    });
    assert.equal(response.status, 204, `save from ${origin}`);
    assert.equal(
      forwardedAuthorization,
      undefined,
      "unsigned local backends remain compatible",
    );
  }
  for (const headers of [
    { origin: "http://localhost:5174", "sec-fetch-site": "same-origin" },
    { origin: "https://localhost:5173", "sec-fetch-site": "same-origin" },
    { origin: "http://evil.example:5173", "sec-fetch-site": "same-origin" },
    { origin: "http://localhost:5173", "sec-fetch-site": "cross-site" },
    { "sec-fetch-site": "same-origin" },
  ]) {
    const response = await fetch(`${url}/api/config`, {
      method: "PATCH",
      headers,
      body: "{}",
    });
    assert.equal(response.status, 403, JSON.stringify(headers));
  }
});

test("cancels the upstream response when the browser disconnects", async (t) => {
  let signalUpstreamClose;
  const upstreamClosed = new Promise((resolve) => {
    signalUpstreamClose = resolve;
  });
  const { gateway } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      await readRequestBody(request);
      response.writeHead(200, { "content-type": "text/plain" });
      response.once("close", signalUpstreamClose);
      response.write("first-chunk");
    },
  });

  const firstChunk = await new Promise((resolve, reject) => {
    const client = httpRequest(
      {
        hostname: "127.0.0.1",
        port: gateway.address().port,
        path: "/api/stream",
        method: "GET",
      },
      (response) => {
        response.once("data", (chunk) => {
          client.destroy();
          resolve(chunk.toString());
        });
      },
    );
    client.once("error", (error) => {
      if (error.code !== "ECONNRESET") reject(error);
    });
    client.end();
  });
  assert.equal(firstChunk, "first-chunk");
  let timeout;
  try {
    await Promise.race([
      upstreamClosed,
      new Promise((_, reject) => {
        timeout = setTimeout(
          () => reject(new Error("upstream was not cancelled")),
          1000,
        );
      }),
    ]);
  } finally {
    clearTimeout(timeout);
  }
});

test("rejects foreign hosts and origins, missing mutation Origin, cross-site fetches, and encoded paths", async (t) => {
  let forwardedRequests = 0;
  const { gateway, url } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      forwardedRequests += 1;
      await readRequestBody(request);
      response.writeHead(204);
      response.end();
    },
  });
  const port = gateway.address().port;

  const foreignHost = await new Promise((resolve, reject) => {
    const request = httpRequest(
      {
        hostname: "127.0.0.1",
        port,
        path: "/healthz",
        headers: { host: `evil.example:${port}` },
      },
      resolve,
    );
    request.once("error", reject);
    request.end();
  });
  foreignHost.resume();
  assert.equal(foreignHost.statusCode, 421);

  const foreignOrigin = await fetch(`${url}/api/chat`, {
    method: "POST",
    headers: {
      origin: `http://evil.example:${port}`,
      "content-type": "application/json",
    },
    body: "{}",
  });
  assert.equal(foreignOrigin.status, 403);

  const missingOrigin = await new Promise((resolve, reject) => {
    const request = httpRequest(
      {
        hostname: "127.0.0.1",
        port,
        path: "/api/chat",
        method: "POST",
        headers: { "content-type": "application/json" },
      },
      resolve,
    );
    request.once("error", reject);
    request.end("{}");
  });
  missingOrigin.resume();
  assert.equal(missingOrigin.statusCode, 403);

  const crossSite = await fetch(`${url}/healthz`, {
    headers: { "sec-fetch-site": "cross-site" },
  });
  assert.equal(crossSite.status, 403);

  const encodedPath = await new Promise((resolve, reject) => {
    const request = httpRequest(
      {
        hostname: "127.0.0.1",
        port,
        path: "/api/%2e%2e/healthz",
        method: "GET",
      },
      resolve,
    );
    request.once("error", reject);
    request.end();
  });
  encodedPath.resume();
  assert.equal(encodedPath.statusCode, 400);
  assert.equal(forwardedRequests, 0);
});

test("refuses a non-loopback backend before binding the gateway", async () => {
  await assert.rejects(
    startGateway({
      env: {
        RUSHDINO_SERVER_URL: "http://169.254.169.254/latest/meta-data",
        RUSHDINO_WEB_PORT: "0",
      },
    }),
    /loopback/i,
  );
});

test("rejects request bodies over 2 MiB before proxying", async (t) => {
  let forwardedRequests = 0;
  const { url } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      forwardedRequests += 1;
      await readRequestBody(request);
      response.writeHead(204);
      response.end();
    },
  });
  const body = Buffer.alloc(2 * 1024 * 1024 + 1, 0x61);
  const response = await fetch(`${url}/api/chat`, {
    method: "POST",
    headers: { origin: url, "content-type": "application/octet-stream" },
    body,
  });
  assert.equal(response.status, 413);
  assert.equal(forwardedRequests, 0);
});
