import assert from "node:assert/strict";
import { createServer, request as httpRequest } from "node:http";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { connect, createServer as createTcpServer } from "node:net";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { createHash, createHmac } from "node:crypto";

import { startGateway } from "./server.mjs";

// Gateway contracts and distinct regressions:
// - HTTP static delivery/security headers: catches public-root wiring and accidental credential-file exposure.
// - Signed proxy transport: catches byte, pathname/query, status, and streaming regressions Rust helper tests cannot see.
// - Browser boundary: catches foreign Host/Origin, cross-site fetch, encoded-path traversal, and non-loopback SSRF.
// - Request limit: catches unbounded proxy buffering before the backend sees an oversized body.
// - Browser session: catches API access without a session started by a one-time launch link,
//   with a forged session or with an agent's caller token (ADR 0063).
// startGateway is the production startup entry point; tests use ephemeral loopback ports and disposable homes.

const liveServers = new Set();
const DEFAULT_SECRET = "gateway-fixture-operator-secret";
// Explicit session headers stay on their fixture's origin.
const sessionTokens = new Map();

function legacySession(secret = DEFAULT_SECRET, prefix = "rdbs1") {
  const key = createHmac("sha256", secret)
    .update("rushdino browser session v1")
    .digest();
  const body = `${prefix}.${Math.floor(Date.now() / 1000) + 3600}.${"ab".repeat(16)}`;
  return `${body}.${createHmac("sha256", key).update(body).digest("hex")}`;
}

function browserFetch(input, init = {}) {
  const target = String(input);
  const cookie = [...sessionTokens].find(([base]) =>
    target.startsWith(`${base}/`),
  )?.[1];
  if (
    cookie === undefined ||
    init.headers?.["x-rushdino-session"] !== undefined
  )
    return fetch(input, init);
  return fetch(input, {
    ...init,
    headers: { ...init.headers, "x-rushdino-session": cookie },
  });
}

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
    session = true,
  } = {},
) {
  if (credentialSecret === undefined && envSecret === undefined)
    credentialSecret = DEFAULT_SECRET;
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

  // Launch tokens the fixture's backend issued; the gateway spends one through the signed redeem route.
  const launchTokens = new Set();
  const upstream = createServer((request, response) => {
    if (request.url === "/api/web/launch-tokens/redeem") {
      void redeemLaunchToken(request, response, launchTokens);
      return;
    }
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

  const url = baseUrl(gateway);
  const issueLaunchToken = () => {
    const token = `rdlt_fixture_${launchTokens.size}_${Date.now()}`;
    launchTokens.add(token);
    return token;
  };
  t.after(async () => {
    sessionTokens.delete(url);
    await Promise.all([closeServer(gateway), closeServer(upstream)]);
    await rm(home, { recursive: true, force: true });
  });
  if (session) {
    const launched = await browserFetch(
      `${url}/?launch=${issueLaunchToken()}`,
      {
        redirect: "manual",
      },
    );
    assert.equal(launched.status, 303);
    sessionTokens.set(
      url,
      new URLSearchParams(
        new URL(launched.headers.get("location"), url).hash.slice(1),
      ).get("rushdino-session"),
    );
  }

  return { home, publicDir, upstream, gateway, url, issueLaunchToken };
}

async function redeemLaunchToken(request, response, launchTokens) {
  const { token } = JSON.parse((await readRequestBody(request)).toString());
  const signed = /^HMAC-SHA256 /.test(request.headers.authorization ?? "");
  if (signed && launchTokens.delete(token))
    return writeJson(response, 200, { redeemed: true });
  writeJson(response, 401, { error: "launch_token_invalid" });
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

function writeJson(response, status, value) {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
}

async function startOpenRouterSession(url) {
  const response = await browserFetch(
    `${url}/api/web/openrouter/connect/start`,
    {
      method: "POST",
      headers: { origin: url, "content-type": "application/json" },
      body: "{}",
    },
  );
  return { response, payload: await response.json() };
}

async function openRouterCallback(gateway, target, headers = {}) {
  const port = gateway.address().port;
  return new Promise((resolve, reject) => {
    const request = httpRequest(
      {
        hostname: "127.0.0.1",
        port,
        path: target,
        method: "GET",
        headers: {
          host: `localhost:${port}`,
          "sec-fetch-site": "cross-site",
          "sec-fetch-mode": "navigate",
          "sec-fetch-dest": "document",
          ...headers,
        },
      },
      (response) => {
        const chunks = [];
        response.on("data", (chunk) => chunks.push(chunk));
        response.once("end", () =>
          resolve({
            status: response.statusCode,
            headers: response.headers,
            body: Buffer.concat(chunks).toString("utf8"),
          }),
        );
      },
    );
    request.once("error", reject);
    request.end();
  });
}

function assertGatewaySignature(request, path, body, secret) {
  const authorization =
    /^HMAC-SHA256 (\d+)\.([a-f\d]{32})\.([A-Za-z\d_-]+)$/.exec(
      request.headers.authorization ?? "",
    );
  assert.ok(authorization, `gateway should sign ${path}`);
  assert.equal(
    authorization[3],
    expectedSignature(
      secret,
      "POST",
      path,
      body,
      authorization[1],
      authorization[2],
    ),
  );
}

test("serves static assets over HTTP with browser protections and keeps runtime credentials private", async (t) => {
  const secret = "this-secret-must-never-appear-in-a-response";
  const { url } = await fixture(t, { credentialSecret: secret });

  const html = await browserFetch(`${url}/`);
  assert.equal(html.status, 200);
  assert.match(html.headers.get("content-type"), /^text\/html/);
  assert.equal(html.headers.get("cache-control"), "no-store");
  assert.equal(html.headers.get("x-content-type-options"), "nosniff");
  assert.match(
    html.headers.get("content-security-policy"),
    /default-src 'self'/,
  );
  assert.doesNotMatch(await html.text(), new RegExp(secret));

  const asset = await browserFetch(`${url}/app.js`);
  assert.equal(asset.status, 200);
  assert.match(asset.headers.get("content-type"), /javascript/);
  assert.equal(await asset.text(), "globalThis.gatewayFixture = true;");

  const credentialPath = await browserFetch(`${url}/credentials.toml`);
  assert.equal(credentialPath.status, 404);
  assert.doesNotMatch(await credentialPath.text(), new RegExp(secret));
});

test("workspace deep links serve the app while missing assets stay 404", async (t) => {
  const { url } = await fixture(t);
  for (const path of [
    "/chat",
    "/settings?section=providers",
    "/projects/project-1",
    "/brain/memory",
  ]) {
    const response = await browserFetch(`${url}${path}`);
    assert.equal(response.status, 200, path);
    assert.match(response.headers.get("content-type"), /^text\/html/);
    assert.match(await response.text(), /gateway fixture/);
  }
  const head = await browserFetch(`${url}/projects/project-1`, {
    method: "HEAD",
  });
  assert.equal(head.status, 200);
  assert.equal(await head.text(), "");
  for (const path of [
    "/assets/missing.js",
    "/openui/missing.html",
    "/settings.js",
    "/projects/missing.js",
    "/unknown",
  ]) {
    assert.equal((await browserFetch(`${url}${path}`)).status, 404, path);
  }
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
  const panel = await browserFetch(`${url}/openui/panel.html`);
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
  const script = await browserFetch(`${url}/openui/assets/panel.js`, {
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
    const denied = await browserFetch(`${url}${path}`, { headers: opaque });
    assert.equal(denied.status, 403, path);
  }
  const write = await browserFetch(`${url}/api/runs`, {
    method: "POST",
    headers: opaque,
    body: "{}",
  });
  assert.equal(write.status, 403);
  const foreign = await browserFetch(`${url}/openui/panel.html`, {
    headers: {
      origin: "https://foreign.example",
      "sec-fetch-site": "cross-site",
    },
  });
  assert.equal(foreign.status, 403);
  assert.equal(proxied, 0, "opaque requests must never reach the signed proxy");
});

test("serves Studio frames through the signed file route with the revision policy", async (t) => {
  const forwarded = [];
  const policy =
    "sandbox allow-scripts; default-src 'none'; connect-src 'none'";
  const { url } = await fixture(t, {
    envSecret: "studio-fixture-secret",
    upstreamHandler: async (request, response) => {
      forwarded.push({
        url: request.url,
        authorization: request.headers.authorization,
        frameKey: request.headers["x-rushdino-studio-frame-key"],
      });
      if (request.url.endsWith("/missing.js")) {
        response.writeHead(404, { "content-type": "application/json" });
        response.end('{"error":"not found"}');
        return;
      }
      response.writeHead(200, {
        "content-type": "text/html; charset=utf-8",
        "content-security-policy": "default-src *",
        "x-rushdino-studio-csp": policy,
      });
      response.end("<!doctype html><title>studio</title>");
    },
  });
  const opaque = { origin: "null", "sec-fetch-site": "cross-site" };

  const frame = await fetch(`${url}/studio-frame/music/2/k3y/index.html`, {
    headers: opaque,
  });
  assert.equal(frame.status, 200);
  assert.equal(frame.headers.get("content-security-policy"), policy);
  assert.equal(frame.headers.get("x-frame-options"), "SAMEORIGIN");
  assert.equal(frame.headers.get("x-rushdino-studio-csp"), null);
  assert.equal(frame.headers.get("access-control-allow-origin"), "*");
  assert.equal(await frame.text(), "<!doctype html><title>studio</title>");
  assert.equal(
    forwarded[0].url,
    "/api/studios/music/revisions/2/files/index.html",
  );
  assert.match(forwarded[0].authorization, /^HMAC-SHA256 /);
  assert.equal(forwarded[0].frameKey, "k3y");

  const direct = await browserFetch(
    `${url}/api/studios/music/revisions/2/files/index.html`,
  );
  assert.equal(direct.headers.get("content-security-policy"), policy);

  const missing = await browserFetch(
    `${url}/studio-frame/music/2/k3y/missing.js`,
    {
      headers: opaque,
    },
  );
  assert.equal(missing.status, 404);
  assert.match(missing.headers.get("content-security-policy"), /^sandbox;/);

  const before = forwarded.length;
  for (const [path, init, status] of [
    [
      "/studio-frame/music/2/k3y/index.html",
      { method: "POST", headers: opaque },
      403,
    ],
    ["/studio-frame/music/latest/k3y/index.html", { headers: opaque }, 404],
    ["/studio-frame/Music/2/k3y/index.html", { headers: opaque }, 404],
    [
      "/studio-frame/music/2/k3y/index.html",
      {
        headers: {
          origin: "https://foreign.example",
          "sec-fetch-site": "cross-site",
        },
      },
      403,
    ],
    ["/studio-frame/music/2/index.html", { headers: opaque }, 404],
    ["/studio-frame/music/2/k.y/index.html", { headers: opaque }, 404],
    [
      "/studio-frame/music/2/k3y/index.html",
      { headers: { "sec-fetch-dest": "document", "sec-fetch-site": "none" } },
      403,
    ],
    [
      "/api/studios/music/revisions/2/files/index.html",
      { headers: { "sec-fetch-dest": "document", "sec-fetch-site": "none" } },
      403,
    ],
    ["/api/studios", { headers: opaque }, 403],
  ]) {
    const response = await browserFetch(`${url}${path}`, init);
    assert.equal(response.status, status, path);
  }
  assert.equal(
    forwarded.length,
    before,
    "refused frames never reach the proxy",
  );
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
  const response = await browserFetch(`${url}/api/chat${query}`, {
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
  const deletion = await browserFetch(`${url}/api/workflows/test-workflow`, {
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
  const response = await browserFetch(`${url}/api/ping`, {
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
    const response = await browserFetch(`${url}/api/config`, {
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
    assert.match(
      forwardedAuthorization ?? "",
      /^HMAC-SHA256 /,
      "the gateway signs every proxied request",
    );
  }
  for (const headers of [
    { origin: "http://localhost:5174", "sec-fetch-site": "same-origin" },
    { origin: "https://localhost:5173", "sec-fetch-site": "same-origin" },
    { origin: "http://evil.example:5173", "sec-fetch-site": "same-origin" },
    { origin: "http://localhost:5173", "sec-fetch-site": "cross-site" },
    { "sec-fetch-site": "same-origin" },
  ]) {
    const response = await browserFetch(`${url}/api/config`, {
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
        headers: { "x-rushdino-session": sessionTokens.get(baseUrl(gateway)) },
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

  const foreignOrigin = await browserFetch(`${url}/api/chat`, {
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

  const crossSite = await browserFetch(`${url}/healthz`, {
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

test("bridges OpenRouter sign-in through the signed backend and consumes one strict callback", async (t) => {
  const secret = "gateway-openrouter-secret";
  let startBody;
  let completeBody;
  let completeCalls = 0;
  const { url, gateway } = await fixture(t, {
    credentialSecret: secret,
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      if (request.url === "/api/providers/openrouter/connect/start") {
        assertGatewaySignature(request, request.url, body, secret);
        startBody = JSON.parse(body.toString("utf8"));
        const authUrl = new URL("https://openrouter.ai/auth");
        authUrl.searchParams.set("callback_url", startBody.callback_url);
        authUrl.searchParams.set("state", startBody.state);
        authUrl.searchParams.set("code_challenge", "fixture-challenge");
        writeJson(response, 200, {
          session_id: "session-123",
          profile_id: "profile-123",
          auth_url: authUrl.toString(),
        });
      } else if (request.url === "/api/providers/openrouter/connect/complete") {
        assertGatewaySignature(request, request.url, body, secret);
        completeCalls += 1;
        completeBody = JSON.parse(body.toString("utf8"));
        writeJson(response, 200, {
          status: "connected",
          profile_id: "profile-123",
        });
      } else {
        response.writeHead(404);
        response.end();
      }
    },
  });

  const started = await startOpenRouterSession(url);
  assert.equal(started.response.status, 200);
  assert.deepEqual(Object.keys(started.payload).sort(), [
    "auth_url",
    "session_id",
  ]);
  assert.equal(started.payload.session_id, "session-123");
  assert.equal(
    startBody.callback_url,
    `http://localhost:${gateway.address().port}/openrouter/callback`,
  );
  assert.match(startBody.state, /^[A-Za-z0-9_-]{43}$/);
  const authUrl = new URL(started.payload.auth_url);
  assert.equal(authUrl.origin, "https://openrouter.ai");
  assert.equal(authUrl.pathname, "/auth");
  assert.equal(authUrl.searchParams.get("state"), startBody.state);

  const code = "credential-code-must-not-reach-the-browser-response";
  const callbackTarget = `/openrouter/callback?code=${encodeURIComponent(code)}&state=${startBody.state}`;
  const callback = await openRouterCallback(gateway, callbackTarget, {
    origin: "https://openrouter.ai",
  });
  assert.equal(callback.status, 303);
  assert.equal(callback.headers.location, "/openrouter/connect/result");
  assert.doesNotMatch(
    JSON.stringify(callback),
    /credential-code-must-not-reach-the-browser-response/,
  );
  const resultPage = await openRouterCallback(
    gateway,
    callback.headers.location,
  );
  assert.equal(resultPage.status, 200);
  assert.match(resultPage.body, /You can return to RushDino/);
  const resultFetch = await openRouterCallback(
    gateway,
    callback.headers.location,
    { "sec-fetch-mode": "cors", "sec-fetch-dest": "empty" },
  );
  assert.equal(resultFetch.status, 403);
  assert.equal(completeBody.session_id, started.payload.session_id);
  assert.equal(
    completeBody.redirect_url,
    `http://localhost:${gateway.address().port}/openrouter/callback?code=${encodeURIComponent(code)}&state=${startBody.state}`,
  );

  const statusResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  assert.equal(statusResponse.status, 200);
  assert.deepEqual(await statusResponse.json(), {
    status: "connected",
    profile_id: "profile-123",
  });

  const replay = await openRouterCallback(gateway, callbackTarget);
  assert.equal(replay.status, 303);
  assert.equal(completeCalls, 1, "a callback state can complete only once");
});

test("keeps callback admission narrow and consumes malformed known states safely", async (t) => {
  let completeCalls = 0;
  let cancelCalls = 0;
  let startCalls = 0;
  const { url, gateway } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      if (request.url === "/api/providers/openrouter/connect/start") {
        startCalls += 1;
        const start = JSON.parse(body.toString("utf8"));
        const authUrl = new URL("https://openrouter.ai/auth");
        authUrl.searchParams.set("callback_url", start.callback_url);
        authUrl.searchParams.set("state", start.state);
        writeJson(response, 200, {
          session_id: "session-456",
          profile_id: "profile-456",
          auth_url: authUrl.toString(),
        });
      } else if (request.url === "/api/providers/openrouter/connect/complete") {
        completeCalls += 1;
        writeJson(response, 200, {
          status: "connected",
          profile_id: "profile-456",
        });
      } else if (request.url === "/api/providers/openrouter/connect/cancel") {
        cancelCalls += 1;
        writeJson(response, 200, { status: "cancelled" });
      } else {
        response.writeHead(404);
        response.end();
      }
    },
  });
  const crossOriginStart = await browserFetch(
    `${url}/api/web/openrouter/connect/start`,
    {
      method: "POST",
      headers: {
        origin: "http://evil.example",
        "content-type": "application/json",
      },
      body: "{}",
    },
  );
  assert.equal(crossOriginStart.status, 403);
  assert.equal(
    startCalls,
    0,
    "the bridge start stays behind the gateway Origin guard",
  );

  const started = await startOpenRouterSession(url);
  assert.equal(startCalls, 1);
  const state = new URL(started.payload.auth_url).searchParams.get("state");

  const foreignHost = await openRouterCallback(
    gateway,
    `/openrouter/callback?code=valid-code&state=${state}`,
    { host: `evil.example:${gateway.address().port}` },
  );
  assert.equal(foreignHost.status, 421);
  const crossSiteFetch = await openRouterCallback(
    gateway,
    `/openrouter/callback?code=valid-code&state=${state}`,
    { "sec-fetch-mode": "cors", "sec-fetch-dest": "empty" },
  );
  assert.equal(crossSiteFetch.status, 403);
  assert.equal(completeCalls, 0);

  const mismatchedState = await openRouterCallback(
    gateway,
    `/openrouter/callback?code=valid-code&state=${"A".repeat(43)}`,
  );
  assert.equal(mismatchedState.status, 303);
  assert.equal(
    cancelCalls,
    0,
    "an unknown state cannot cancel another session",
  );
  const waitingResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  assert.deepEqual(await waitingResponse.json(), { status: "waiting" });

  const malformed = await openRouterCallback(
    gateway,
    `/openrouter/callback?code=first&code=second&state=${state}`,
  );
  assert.equal(malformed.status, 303);
  assert.equal(
    cancelCalls,
    1,
    "malformed callback cancels its matching backend session",
  );
  const statusResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  assert.deepEqual(await statusResponse.json(), {
    status: "failed",
    message: "OpenRouter sign-in could not be completed. Start again.",
  });
  assert.equal(completeCalls, 0);
});

test("rejects untrusted OpenRouter authorization URLs and cancels the backend session", async (t) => {
  let cancelCalls = 0;
  const { url } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      if (request.url === "/api/providers/openrouter/connect/start") {
        const start = JSON.parse(body.toString("utf8"));
        const authUrl = new URL("https://evil.example/auth");
        authUrl.searchParams.set("callback_url", start.callback_url);
        authUrl.searchParams.set("state", start.state);
        writeJson(response, 200, {
          session_id: "session-untrusted",
          profile_id: "profile-untrusted",
          auth_url: authUrl.toString(),
        });
      } else if (request.url === "/api/providers/openrouter/connect/cancel") {
        cancelCalls += 1;
        writeJson(response, 200, { status: "cancelled" });
      } else {
        response.writeHead(404);
        response.end();
      }
    },
  });

  const started = await startOpenRouterSession(url);
  const responseBody = JSON.stringify(started.payload);
  assert.equal(started.response.status, 502);
  assert.deepEqual(started.payload, {
    message: "OpenRouter sign-in could not be started.",
  });
  assert.doesNotMatch(responseBody, /evil\.example|session-untrusted/);
  assert.equal(cancelCalls, 1);
});

test("cancels an in-flight OpenRouter completion and reports its safe terminal status", async (t) => {
  let finishCompletion;
  let signalCompletionStarted;
  const completionStarted = new Promise((resolve) => {
    signalCompletionStarted = resolve;
  });
  const cancellationRequested = new Promise((resolve) => {
    finishCompletion = resolve;
  });
  const { url, gateway } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      if (request.url === "/api/providers/openrouter/connect/start") {
        const start = JSON.parse(body.toString("utf8"));
        const authUrl = new URL("https://openrouter.ai/auth");
        authUrl.searchParams.set("callback_url", start.callback_url);
        authUrl.searchParams.set("state", start.state);
        writeJson(response, 200, {
          session_id: "session-race",
          profile_id: "profile-race",
          auth_url: authUrl.toString(),
        });
      } else if (request.url === "/api/providers/openrouter/connect/complete") {
        signalCompletionStarted();
        await cancellationRequested;
        writeJson(response, 409, {
          message: "private code and secret must not escape",
        });
      } else if (request.url === "/api/providers/openrouter/connect/cancel") {
        finishCompletion();
        writeJson(response, 200, { status: "cancelled" });
      } else {
        response.writeHead(404);
        response.end();
      }
    },
  });
  const started = await startOpenRouterSession(url);
  const state = new URL(started.payload.auth_url).searchParams.get("state");
  const callbackPromise = openRouterCallback(
    gateway,
    `/openrouter/callback?code=private-code&state=${state}`,
  );
  await completionStarted;

  const cancelResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/cancel`,
    {
      method: "POST",
      headers: { origin: url, "content-type": "application/json" },
      body: JSON.stringify({ session_id: started.payload.session_id }),
    },
  );
  assert.equal(cancelResponse.status, 200);
  assert.deepEqual(await cancelResponse.json(), { status: "cancelled" });
  assert.equal((await callbackPromise).status, 303);

  const statusResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  const statusBody = await statusResponse.text();
  assert.deepEqual(JSON.parse(statusBody), {
    status: "failed",
    message: "OpenRouter sign-in was cancelled.",
  });
  assert.doesNotMatch(statusBody, /private-code|private code|secret/);
});

test("sanitizes backend completion failures and never returns callback codes or credentials", async (t) => {
  const code = "openrouter-code-private-sentinel";
  const credential = "openrouter-key-private-sentinel";
  const { url, gateway } = await fixture(t, {
    upstreamHandler: async (request, response) => {
      const body = await readRequestBody(request);
      if (request.url === "/api/providers/openrouter/connect/start") {
        const start = JSON.parse(body.toString("utf8"));
        const authUrl = new URL("https://openrouter.ai/auth");
        authUrl.searchParams.set("callback_url", start.callback_url);
        authUrl.searchParams.set("state", start.state);
        writeJson(response, 200, {
          session_id: "session-error",
          profile_id: "profile-error",
          auth_url: authUrl.toString(),
        });
      } else if (request.url === "/api/providers/openrouter/connect/complete") {
        writeJson(response, 500, { message: `${code} ${credential}` });
      } else {
        response.writeHead(404);
        response.end();
      }
    },
  });
  const started = await startOpenRouterSession(url);
  const state = new URL(started.payload.auth_url).searchParams.get("state");
  const callback = await openRouterCallback(
    gateway,
    `/openrouter/callback?code=${code}&state=${state}`,
  );
  assert.equal(callback.status, 303);
  assert.equal(callback.headers.location, "/openrouter/connect/result");
  const callbackOutput = `${callback.body}${JSON.stringify(callback.headers)}`;
  assert.doesNotMatch(callbackOutput, new RegExp(code));
  assert.doesNotMatch(callbackOutput, new RegExp(credential));

  const statusResponse = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  const statusBody = await statusResponse.text();
  assert.deepEqual(JSON.parse(statusBody), {
    status: "failed",
    message: "OpenRouter sign-in failed. Start again.",
  });
  assert.doesNotMatch(statusBody, new RegExp(code));
  assert.doesNotMatch(statusBody, new RegExp(credential));
});

test("launch uses a fragment, never ambient cookies, and explicit sessions stop at the gateway", async (t) => {
  let seen;
  const { url, issueLaunchToken } = await fixture(t, {
    session: false,
    upstreamHandler: async (request) => {
      seen = request.headers;
      await readRequestBody(request);
    },
  });
  const launched = await fetch(`${url}/tasks?launch=${issueLaunchToken()}`, {
    redirect: "manual",
  });
  assert.equal(launched.status, 303);
  assert.equal(launched.headers.get("set-cookie"), null);
  const redirect = new URL(launched.headers.get("location"), url);
  assert.equal(redirect.pathname, "/tasks");
  assert.equal(redirect.search, "");
  const session = new URLSearchParams(redirect.hash.slice(1)).get(
    "rushdino-session",
  );
  assert.ok(session);
  assert.equal(
    (
      await fetch(`${url}/api/config`, {
        headers: { cookie: `rushdino_session_${new URL(url).port}=${session}` },
      })
    ).status,
    401,
  );
  assert.equal(
    (
      await fetch(`${url}/api/config`, {
        headers: { "x-rushdino-session": session },
      })
    ).status,
    200,
  );
  assert.equal(seen["x-rushdino-session"], undefined);
  assert.equal(seen.cookie, undefined);
  for (const prefix of ["rdbs1", "rdbs2"]) {
    assert.equal(
      (
        await fetch(`${url}/api/config`, {
          headers: {
            "x-rushdino-session": legacySession(DEFAULT_SECRET, prefix),
          },
        })
      ).status,
      401,
      "a correctly signed legacy cookie/domain cannot be replayed as an explicit header with the same API secret",
    );
  }
});

test("refuses API requests without a session, with a forged one or with a caller token, and starts one from a launch link once", async (t) => {
  let forwardedRequests = 0;
  const devOrigin = "http://127.0.0.1:5173";
  const { url, issueLaunchToken } = await fixture(t, {
    session: false,
    devOrigin,
    upstreamHandler: async (request, response) => {
      forwardedRequests += 1;
      assert.equal(
        request.headers.cookie,
        undefined,
        "cookies stay at the gateway",
      );
      assert.equal(request.headers["x-rushdino-caller-token"], undefined);
      await readRequestBody(request);
      response.writeHead(204);
      response.end();
    },
  });
  const sameOrigin = { origin: url, "sec-fetch-site": "same-origin" };
  const port = new URL(url).port;
  for (const [label, headers] of [
    ["no session", {}],
    ["forged cookie", { cookie: `rushdino_session_${port}=${"0".repeat(64)}` }],
    ["caller token", { "x-rushdino-caller-token": "rdct_agent" }],
  ]) {
    const response = await fetch(`${url}/api/config`, {
      method: "PATCH",
      headers: { ...sameOrigin, ...headers },
      body: "{}",
    });
    assert.equal(response.status, 401, label);
  }
  const unknown = await fetch(`${url}/?launch=rdlt_unknown`, {
    redirect: "manual",
  });
  assert.equal(unknown.status, 401);
  assert.equal(unknown.headers.get("set-cookie"), null);

  const token = issueLaunchToken();
  const launched = await fetch(`${url}/tasks?launch=${token}`, {
    redirect: "manual",
  });
  assert.equal(launched.status, 303);
  const location = new URL(launched.headers.get("location"));
  assert.equal(location.origin + location.pathname, `${devOrigin}/tasks`);
  assert.equal(launched.headers.get("set-cookie"), null);
  const cookie = new URLSearchParams(location.hash.slice(1)).get(
    "rushdino-session",
  );
  const again = await fetch(`${url}/?launch=${token}`, { redirect: "manual" });
  assert.equal(again.status, 401, "a launch token works once");

  const withCaller = await fetch(`${url}/api/config`, {
    headers: {
      "x-rushdino-session": cookie,
      "x-rushdino-caller-token": "rdct_agent",
    },
  });
  assert.equal(withCaller.status, 401, "a caller token never rides a session");
  assert.equal(forwardedRequests, 0);
  const admitted = await fetch(`${url}/api/config`, {
    method: "PATCH",
    headers: { ...sameOrigin, "x-rushdino-session": cookie },
    body: "{}",
  });
  assert.equal(admitted.status, 204);
  assert.equal(forwardedRequests, 1);
});

test("refuses to start without an API secret to sign with", async (t) => {
  const home = await mkdtemp(join(tmpdir(), "rushdino-web-gateway-"));
  t.after(() => rm(home, { recursive: true, force: true }));
  await assert.rejects(
    startGateway({ env: { RUSHDINO_HOME: home, RUSHDINO_WEB_PORT: "0" } }),
    /No API secret/,
  );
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
  const response = await browserFetch(`${url}/api/chat`, {
    method: "POST",
    headers: { origin: url, "content-type": "application/octet-stream" },
    body,
  });
  assert.equal(response.status, 413);
  assert.equal(forwardedRequests, 0);
});

function countingOpenRouterBackend(calls) {
  return async (request, response) => {
    const body = await readRequestBody(request);
    if (request.url === "/api/providers/openrouter/connect/start") {
      calls.start += 1;
      const start = JSON.parse(body.toString("utf8"));
      const authUrl = new URL("https://openrouter.ai/auth");
      authUrl.searchParams.set("callback_url", start.callback_url);
      authUrl.searchParams.set("state", start.state);
      writeJson(response, 200, {
        session_id: `session-${calls.start}`,
        profile_id: `profile-${calls.start}`,
        auth_url: authUrl.toString(),
      });
    } else if (request.url === "/api/providers/openrouter/connect/cancel") {
      calls.cancel += 1;
      writeJson(response, 200, { status: "cancelled" });
    } else {
      calls.other += 1;
      response.writeHead(404);
      response.end();
    }
  };
}

test("fails the waiting OpenRouter sign-in when the user denies access", async (t) => {
  const calls = { start: 0, cancel: 0, other: 0 };
  const { url, gateway } = await fixture(t, {
    upstreamHandler: countingOpenRouterBackend(calls),
  });
  const started = await startOpenRouterSession(url);
  assert.equal(started.response.status, 200);

  const denied = await openRouterCallback(
    gateway,
    "/openrouter/callback?error=access_denied",
  );
  assert.equal(denied.status, 303);
  assert.equal(calls.cancel, 1, "denial cancels the backend session");
  const status = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
  );
  assert.deepEqual(await status.json(), {
    status: "failed",
    message: "OpenRouter sign-in was declined. Start again.",
  });
  assert.equal(calls.other, 0, "a denial never completes the sign-in");
});

test("leaves concurrent OpenRouter sign-ins waiting when a denial cannot name one", async (t) => {
  const calls = { start: 0, cancel: 0, other: 0 };
  const { url, gateway } = await fixture(t, {
    upstreamHandler: countingOpenRouterBackend(calls),
  });
  const first = await startOpenRouterSession(url);
  const second = await startOpenRouterSession(url);

  await openRouterCallback(gateway, "/openrouter/callback?error=access_denied");
  assert.equal(calls.cancel, 0);
  for (const started of [first, second]) {
    const status = await browserFetch(
      `${url}/api/web/openrouter/connect/status?session_id=${started.payload.session_id}`,
    );
    assert.deepEqual(await status.json(), { status: "waiting" });
  }
});

test("caps OpenRouter sign-in sessions and frees them when they expire", async (t) => {
  const calls = { start: 0, cancel: 0, other: 0 };
  const { url } = await fixture(t, {
    upstreamHandler: countingOpenRouterBackend(calls),
  });
  const sessions = [];
  for (let index = 0; index < 32; index += 1) {
    const started = await startOpenRouterSession(url);
    assert.equal(started.response.status, 200);
    sessions.push(started.payload.session_id);
  }

  const capped = await startOpenRouterSession(url);
  assert.equal(capped.response.status, 503);
  assert.deepEqual(capped.payload, {
    message: "Too many OpenRouter sign-in sessions. Try again shortly.",
  });
  assert.equal(calls.start, 32, "a capped start never reaches the backend");

  const realNow = Date.now;
  const later = realNow() + 5 * 60 * 1000;
  Date.now = () => later;
  t.after(() => {
    Date.now = realNow;
  });
  const expired = await browserFetch(
    `${url}/api/web/openrouter/connect/status?session_id=${sessions[0]}`,
  );
  assert.equal(expired.status, 404);
  assert.deepEqual(await expired.json(), {
    status: "failed",
    message: "OpenRouter sign-in session expired. Start again.",
  });
  const restarted = await startOpenRouterSession(url);
  assert.equal(restarted.response.status, 200, "expired sessions free slots");
});

// Restart and session integrity are exercised through the public HTTP boundary.
test("browser sessions survive restart but reject tampering, expiry and secret rotation", async (t) => {
  const { gateway, upstream, url, home, publicDir } = await fixture(t);
  const cookie = sessionTokens.get(url);
  const port = new URL(url).port;
  await closeServer(gateway);
  const env = {
    RUSHDINO_HOME: home,
    RUSHDINO_SERVER_URL: baseUrl(upstream),
    RUSHDINO_WEB_PORT: port,
  };
  let restarted = await startGateway({ env, staticDir: publicDir });
  liveServers.add(restarted);
  t.after(() => closeServer(restarted));
  const status = async (value) =>
    (
      await fetch(`${url}/api/config`, {
        headers: { "x-rushdino-session": value },
      })
    ).status;
  assert.equal(
    await status(cookie),
    200,
    "same session survives a new gateway instance",
  );
  const value = cookie;
  const parts = value.split(".");
  const tampered = value.slice(0, -1) + (value.endsWith("0") ? "1" : "0");
  assert.equal(await status(tampered), 401);
  parts[1] = String(Number(parts[1]) + 86400);
  assert.equal(await status(parts.join(".")), 401, "expiry cannot be extended");
  const key = createHmac("sha256", DEFAULT_SECRET)
    .update("rushdino browser session v2")
    .digest();
  const body = `rdbs2.${Math.floor(Date.now() / 1000) - 1}.${"ab".repeat(16)}`;
  const expired = `${body}.${createHmac("sha256", key).update(body).digest("hex")}`;
  assert.equal(
    await status(expired),
    401,
    "valid signature does not bypass expiry",
  );
  await closeServer(restarted);
  restarted = await startGateway({
    env: { ...env, RUSHDINO_API_SECRET: "rotated-secret" },
    staticDir: publicDir,
  });
  liveServers.add(restarted);
  assert.equal(
    await status(cookie),
    401,
    "secret rotation revokes previous sessions",
  );
});

test("proxies only authenticated dictation upgrades with signed credentials and both upgrade heads", async (t) => {
  let seen;
  let resolveReceived;
  const received = new Promise((resolve) => {
    resolveReceived = resolve;
  });
  const upstream = await listen(
    createTcpServer((peer) => {
      let pending = Buffer.alloc(0);
      let upgraded = false;
      let awaitingHead = true;
      peer.on("data", (chunk) => {
        if (!upgraded) {
          pending = Buffer.concat([pending, chunk]);
          const boundary = pending.indexOf("\r\n\r\n");
          if (boundary < 0) return;
          const [requestLine, ...headerLines] = pending
            .subarray(0, boundary)
            .toString()
            .split("\r\n");
          const headers = Object.fromEntries(
            headerLines.map((line) => {
              const colon = line.indexOf(":");
              return [
                line.slice(0, colon).toLowerCase(),
                line.slice(colon + 1).trim(),
              ];
            }),
          );
          seen = { url: requestLine.split(" ")[1], headers };
          pending = pending.subarray(boundary + 4);
          upgraded = true;
          peer.write(
            "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\nserver-head",
          );
          if (!pending.length) return;
          chunk = pending;
        }
        if (awaitingHead) {
          awaitingHead = false;
          resolveReceived(chunk.toString());
        } else {
          peer.write(`echo:${chunk}`);
        }
      });
    }),
  );
  const gateway = await startGateway({
    env: {
      RUSHDINO_API_SECRET: DEFAULT_SECRET,
      RUSHDINO_SERVER_URL: baseUrl(upstream),
      RUSHDINO_WEB_PORT: "0",
    },
  });
  liveServers.add(gateway);
  const url = baseUrl(gateway);
  const sessionKey = createHmac("sha256", DEFAULT_SECRET)
    .update("rushdino browser session v2")
    .digest();
  const sessionBody = `rdbs2.${Math.floor(Date.now() / 1000) + 60}.00000000000000000000000000000000`;
  const signature = createHmac("sha256", sessionKey)
    .update(sessionBody)
    .digest("hex");
  const cookie = `${sessionBody}.${signature}`;
  t.after(async () => {
    await Promise.all([closeServer(gateway), closeServer(upstream)]);
  });
  const socket = connect(gateway.address().port, "127.0.0.1");
  t.after(() => socket.destroy());
  const response = new Promise((resolve, reject) => {
    let data = "";
    socket.on("data", (chunk) => {
      data += chunk.toString();
      if (data.includes("server-head")) resolve(data);
    });
    socket.once("error", reject);
  });
  socket.write(
    `GET /api/ws/dictation?mode=test HTTP/1.1\r\nHost: 127.0.0.1:${gateway.address().port}\r\nOrigin: ${url}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Protocol: rushdino-session.${cookie}\r\nAuthorization: client-secret\r\nX-Rushdino-Task-Token: client-task\r\n\r\nclient-head`,
  );
  const handshake = await response;
  assert.match(handshake, /^HTTP\/1\.1 101 /);
  assert.match(handshake, /server-head$/);
  assert.equal(await received, "client-head");
  assert.equal(seen.url, "/api/ws/dictation?mode=test");
  assert.equal(seen.headers.cookie, undefined);
  assert.equal(seen.headers["sec-websocket-protocol"], undefined);
  assert.equal(seen.headers["x-rushdino-session"], undefined);
  assert.equal(seen.headers["x-rushdino-task-token"], undefined);
  const auth = /^HMAC-SHA256 (\d+)\.([a-f\d]{32})\.([A-Za-z\d_-]+)$/.exec(
    seen.headers.authorization,
  );
  assert.ok(auth);
  assert.equal(
    auth[3],
    expectedSignature(
      DEFAULT_SECRET,
      "GET",
      "/api/ws/dictation",
      Buffer.alloc(0),
      auth[1],
      auth[2],
    ),
  );
  const echo = new Promise((resolve) =>
    socket.once("data", (data) => resolve(data.toString())),
  );
  socket.write("later");
  assert.equal(await echo, "echo:later");
  socket.destroy();
});

test("rejects untrusted dictation upgrades before reaching the backend", async (t) => {
  const { upstream, gateway, url } = await fixture(t);
  let upgrades = 0;
  upstream.on("upgrade", (_request, socket) => {
    upgrades++;
    socket.destroy();
  });
  const port = gateway.address().port;
  const cookie = sessionTokens.get(url);
  const credential = `Sec-WebSocket-Protocol: rushdino-session.${cookie}`;
  const cases = [
    ["/api/ws/dictation", `Host: evil.test:${port}\r\n${credential}`, 421],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\nSec-WebSocket-Protocol: rushdino-session.${legacySession()}`,
      401,
    ],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\nOrigin: http://evil.test\r\n${credential}`,
      403,
    ],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\nSec-Fetch-Site: cross-site\r\n${credential}`,
      403,
    ],
    ["/api/ws/dictation", `Host: 127.0.0.1:${port}`, 401],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\nCookie: rushdino_session_${port}=${cookie}`,
      401,
    ],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\n${credential}\r\nX-Rushdino-Session: ${cookie}`,
      401,
    ],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\n${credential}, rushdino-session.${cookie}`,
      401,
    ],
    [
      "/api/ws/dictation",
      `Host: 127.0.0.1:${port}\r\n${credential}\r\nX-Rushdino-Caller-Token: agent`,
      401,
    ],
    ["/api/ws/other", `Host: 127.0.0.1:${port}\r\n${credential}`, 404],
    ["/api/ws/%64ictation", `Host: 127.0.0.1:${port}\r\n${credential}`, 400],
  ];
  for (const [path, headers, status] of cases) {
    const socket = connect(port, "127.0.0.1");
    const response = new Promise((resolve, reject) => {
      socket.once("data", (data) => resolve(data.toString()));
      socket.once("error", reject);
    });
    socket.write(
      `GET ${path} HTTP/1.1\r\n${headers}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n`,
    );
    assert.match(await response, new RegExp(`^HTTP/1\\.1 ${status} `));
    socket.destroy();
  }
  assert.equal(upgrades, 0);
});
