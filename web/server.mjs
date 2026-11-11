import {
  createHash,
  createHmac,
  randomBytes,
  timingSafeEqual,
} from "node:crypto";
import { createReadStream } from "node:fs";
import { realpath, readFile, stat } from "node:fs/promises";
import { createServer, request as httpRequest } from "node:http";
import { isIP } from "node:net";
import { dirname, extname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createOpenRouterConnectBridge } from "./openrouter-connect.mjs";

const WEB_DIR = dirname(fileURLToPath(import.meta.url));
const DEFAULT_SERVER_URL = "http://127.0.0.1:28847";
const DEFAULT_PORT = 3000;
const MAX_BODY_BYTES = 2 * 1024 * 1024;
const LOOPBACK_HOST = "127.0.0.1";
const STUDIO_FRAME_PREFIX = "/studio-frame/";
const STUDIO_CSP_HEADER = "x-rushdino-studio-csp";
const STUDIO_FRAME_KEY_HEADER = "x-rushdino-studio-frame-key";
// For a Studio response that carries no policy of its own, such as an error.
const STUDIO_FALLBACK_POLICY =
  "sandbox; default-src 'none'; frame-ancestors 'self'";
const CONTENT_TYPES = new Map([
  [".css", "text/css; charset=utf-8"],
  [".html", "text/html; charset=utf-8"],
  [".ico", "image/x-icon"],
  [".js", "text/javascript; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".map", "application/json; charset=utf-8"],
  [".png", "image/png"],
  [".svg", "image/svg+xml"],
  [".txt", "text/plain; charset=utf-8"],
  [".webp", "image/webp"],
  [".woff", "font/woff"],
  [".woff2", "font/woff2"],
]);
const HOP_BY_HOP_HEADERS = new Set([
  "connection",
  "keep-alive",
  "proxy-authenticate",
  "proxy-authorization",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
]);
// A browser session starts from a one-time launch token the server issued (`rushdino open`)
// and survives restarts with the same API secret (ADR 0063).
const SESSION_TTL_MS = 30 * 24 * 60 * 60 * 1000;
const LAUNCH_REDEEM_PATH = "/api/web/launch-tokens/redeem";
const CALLER_TOKEN_HEADER = "x-rushdino-caller-token";
const SESSION_HEADER = "x-rushdino-session";
const SESSION_PROTOCOL_PREFIX = "rushdino-session.";
const SUPPORTED_METHODS = new Set([
  "GET",
  "HEAD",
  "POST",
  "PUT",
  "PATCH",
  "DELETE",
]);

/** Start the loopback gateway. `env` and `staticDir` are ordinary startup configuration. */
export async function startGateway({
  env = process.env,
  staticDir = join(WEB_DIR, "dist"),
} = {}) {
  const port = readPort(env.RUSHDINO_WEB_PORT);
  const serverUrl = resolveServerUrl(env.RUSHDINO_SERVER_URL);
  const developmentOrigins = resolveDevelopmentOrigins(
    env.RUSHDINO_WEB_DEV_ORIGIN,
  );
  const secret = await loadApiSecret(env);
  if (!secret) {
    throw new Error(
      "No API secret: start the RushDino server once so it writes RUSHDINO_HOME/credentials.toml, or set RUSHDINO_API_SECRET.",
    );
  }
  const assetsRoot = resolve(staticDir);
  const sessionKey = createHmac("sha256", secret)
    .update("rushdino browser session v2")
    .digest();
  const openrouterConnect = createOpenRouterConnectBridge({
    serverUrl,
    signRequest: (method, pathname, body) =>
      createAuthorizationHeader(secret, method, pathname, body),
  });

  const server = createServer((request, response) => {
    void handleRequest(request, response, {
      server,
      serverUrl,
      secret,
      assetsRoot,
      developmentOrigins,
      openrouterConnect,
      sessionKey,
    }).catch(() => {
      if (response.destroyed || response.writableEnded) return;
      if (response.headersSent) {
        response.destroy();
      } else {
        sendText(response, 500, "Internal Server Error");
      }
    });
  });

  server.on("upgrade", (request, socket, head) => {
    proxyUpgrade(request, socket, head, {
      server,
      serverUrl,
      secret,
      developmentOrigins,
      sessionKey,
    });
  });

  await new Promise((resolveListen, rejectListen) => {
    const onError = (error) => {
      server.off("listening", onListening);
      rejectListen(error);
    };
    const onListening = () => {
      server.off("error", onError);
      resolveListen();
    };
    server.once("error", onError);
    server.once("listening", onListening);
    server.listen(port, LOOPBACK_HOST);
  });

  return server;
}

async function handleRequest(request, response, context) {
  applySecurityHeaders(response);
  const target = request.url;
  if (!isSafeRequestTarget(target))
    return sendText(response, 400, "Bad Request");

  const { pathname } = splitTarget(target);
  const expectedPort = context.server.address().port;
  if (pathname === "/openrouter/callback") {
    return context.openrouterConnect.handleCallback(
      request,
      response,
      target,
      expectedPort,
    );
  }
  if (pathname === "/openrouter/connect/result") {
    return context.openrouterConnect.handleResult(
      request,
      response,
      expectedPort,
    );
  }
  const origin = validateBrowserRequest(
    request,
    expectedPort,
    context.developmentOrigins,
    pathname,
  );
  if (!origin.ok) return sendText(response, origin.status, origin.message);

  const launchToken = launchTokenOf(request, target, pathname);
  if (launchToken !== null)
    return launch(response, launchToken, pathname, context);
  if (
    (pathname.startsWith("/api/") || isStudioFile(pathname)) &&
    !pathname.startsWith(STUDIO_FRAME_PREFIX)
  ) {
    if (request.headers[CALLER_TOKEN_HEADER] !== undefined)
      return sendText(
        response,
        401,
        "Caller tokens are not accepted by the web workspace",
      );
    if (!hasSession(request, context))
      return sendText(
        response,
        401,
        `No browser session: open a launch link from \`rushdino open --url http://127.0.0.1:${expectedPort}\``,
      );
  }

  if (context.openrouterConnect.handlesApiPath(pathname)) {
    return context.openrouterConnect.handleApiRequest(
      request,
      response,
      target,
      expectedPort,
    );
  }
  const studioFile = studioFileRoute(pathname);
  if (studioFile) {
    if (request.method !== "GET" && request.method !== "HEAD") {
      response.setHeader("allow", "GET, HEAD");
      return sendText(response, 405, "Method Not Allowed");
    }
    return proxyRequest(
      request,
      response,
      studioFile.target,
      studioFile.target,
      context,
      { studioFrameKey: studioFile.key },
    );
  }
  if (pathname.startsWith(STUDIO_FRAME_PREFIX))
    return sendText(response, 404, "Not Found");
  if (pathname.startsWith("/api/") || pathname === "/healthz") {
    if (!SUPPORTED_METHODS.has(request.method)) {
      response.setHeader("allow", "GET, HEAD, POST, PUT, PATCH, DELETE");
      return sendText(response, 405, "Method Not Allowed");
    }
    return proxyRequest(request, response, target, pathname, context);
  }

  if (request.method !== "GET" && request.method !== "HEAD") {
    response.setHeader("allow", "GET, HEAD");
    return sendText(response, 405, "Method Not Allowed");
  }
  return serveAsset(request, response, pathname, context.assetsRoot);
}

function proxyUpgrade(request, socket, head, context) {
  const reject = (status, message) => {
    if (!socket.destroyed) {
      socket.end(
        `HTTP/1.1 ${status} ${message}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n`,
      );
    }
  };
  socket.on("error", () => socket.destroy());
  const target = request.url;
  if (!isSafeRequestTarget(target)) return reject(400, "Bad Request");
  const { pathname } = splitTarget(target);
  const port = context.server.address().port;
  const origin = validateBrowserRequest(
    request,
    port,
    context.developmentOrigins,
    pathname,
  );
  if (!origin.ok) return reject(origin.status, origin.message);
  if (pathname !== "/api/ws/dictation") return reject(404, "Not Found");
  if (request.method !== "GET") return reject(405, "Method Not Allowed");
  if (request.headers.upgrade?.toLowerCase() !== "websocket")
    return reject(400, "Bad Request");
  if (
    request.headers[CALLER_TOKEN_HEADER] !== undefined ||
    !hasSession(request, context, true)
  )
    return reject(401, "Unauthorized");

  const headers = forwardedRequestHeaders(request.headers);
  headers.connection = "Upgrade";
  headers.upgrade = "websocket";
  headers.authorization = createAuthorizationHeader(
    context.secret,
    "GET",
    pathname,
    Buffer.alloc(0),
  );
  const upstream = httpRequest(new URL(target, context.serverUrl), {
    method: "GET",
    headers,
  });
  let upstreamSocket;
  const closeUpstream = () => {
    upstream.destroy();
    upstreamSocket?.destroy();
  };
  socket.once("end", closeUpstream);
  socket.once("close", closeUpstream);
  upstream.once("upgrade", (response, peer, upstreamHead) => {
    upstreamSocket = peer;
    peer.on("error", () => peer.destroy());
    peer.once("close", () => socket.destroy());
    if (socket.destroyed) return peer.destroy();
    let handshake = `HTTP/1.1 ${response.statusCode} ${response.statusMessage}\r\n`;
    for (let i = 0; i < response.rawHeaders.length; i += 2)
      handshake += `${response.rawHeaders[i]}: ${response.rawHeaders[i + 1]}\r\n`;
    socket.write(`${handshake}\r\n`);
    if (upstreamHead.length) socket.write(upstreamHead);
    if (head.length) peer.write(head);
    socket.pipe(peer);
    peer.pipe(socket);
  });
  upstream.once("response", (response) => {
    response.resume();
    reject(response.statusCode ?? 502, response.statusMessage ?? "Bad Gateway");
  });
  upstream.once("error", () => reject(502, "Bad Gateway"));
  upstream.end();
}

function launchTokenOf(request, target, pathname) {
  if (request.method !== "GET" && request.method !== "HEAD") return null;
  if (pathname.startsWith("/api/") || pathname.startsWith(STUDIO_FRAME_PREFIX))
    return null;
  const { search } = splitTarget(target);
  return new URLSearchParams(search).get("launch");
}

function hasSession(request, context, websocket = false) {
  const tokens = [];
  if (typeof request.headers[SESSION_HEADER] === "string")
    tokens.push(request.headers[SESSION_HEADER]);
  if (websocket) {
    for (const protocol of (request.headers["sec-websocket-protocol"] ?? "")
      .split(",")
      .map((value) => value.trim()))
      if (protocol.startsWith(SESSION_PROTOCOL_PREFIX))
        tokens.push(protocol.slice(SESSION_PROTOCOL_PREFIX.length));
  }
  return tokens.length === 1 && verifySession(tokens[0], context.sessionKey);
}

// Same signed-session format as rushdino_security::browser_session.
function verifySession(value, key) {
  if (
    typeof value !== "string" ||
    !/^rdbs2\.\d{1,16}\.[a-f0-9]{32}\.[a-f0-9]{64}$/.test(value)
  )
    return false;
  const [prefix, expires, id, signature] = value.split(".");
  const expiry = Number(expires);
  if (!Number.isSafeInteger(expiry) || expiry <= Math.floor(Date.now() / 1000))
    return false;
  const expected = createHmac("sha256", key)
    .update(`${prefix}.${expires}.${id}`)
    .digest();
  return timingSafeEqual(expected, Buffer.from(signature, "hex"));
}

// Spends the launch token at the server, then starts this gateway's own session and sends the
// browser to the same path without the token (on the Vite origin in development).
async function launch(response, token, pathname, context) {
  const body = Buffer.from(JSON.stringify({ token }));
  const redeemed = await new Promise((resolveStatus) => {
    const upstream = httpRequest(
      new URL(LAUNCH_REDEEM_PATH, context.serverUrl),
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "content-length": String(body.length),
          authorization: createAuthorizationHeader(
            context.secret,
            "POST",
            LAUNCH_REDEEM_PATH,
            body,
          ),
        },
      },
    );
    upstream.once("response", (reply) => {
      reply.resume();
      resolveStatus(reply.statusCode === 200);
    });
    upstream.once("error", () => resolveStatus(false));
    upstream.end(body);
  });
  if (!redeemed) {
    return sendText(
      response,
      401,
      "This launch link is invalid, already used or expired. Run `rushdino open` for a new one.",
    );
  }
  const expires = Math.floor((Date.now() + SESSION_TTL_MS) / 1000);
  const bodyValue = `rdbs2.${expires}.${randomBytes(16).toString("hex")}`;
  const signature = createHmac("sha256", context.sessionKey)
    .update(bodyValue)
    .digest("hex");
  const id = `${bodyValue}.${signature}`;
  response.statusCode = 303;
  response.setHeader(
    "location",
    `${context.developmentOrigins?.[0] ?? ""}${pathname}#rushdino-session=${id}`,
  );
  response.end();
}

function isSafeRequestTarget(target) {
  if (
    typeof target !== "string" ||
    !target.startsWith("/") ||
    target.startsWith("//")
  )
    return false;
  if (
    target.includes("\\") ||
    target.includes("#") ||
    /[\u0000-\u001f\u007f]/.test(target)
  )
    return false;
  const { pathname } = splitTarget(target);
  if (pathname.includes("%")) return false;
  return !pathname
    .split("/")
    .some((segment) => segment === "." || segment === "..");
}

function splitTarget(target) {
  const queryAt = target.indexOf("?");
  return queryAt < 0
    ? { pathname: target, search: "" }
    : { pathname: target.slice(0, queryAt), search: target.slice(queryAt) };
}

function isPanelAsset(pathname) {
  return (
    pathname === "/openui/panel.html" ||
    /^\/openui\/assets\/[a-zA-Z0-9_.-]+\.(js|css)$/.test(pathname)
  );
}

// Maps `/studio-frame/<id>/<revision>/<key>/<path>` to the operator's Studio
// file route and the frame key it must present; its response carries the
// revision's own policy (ADR 0035).
function studioFileRoute(pathname) {
  const match =
    /^\/studio-frame\/([a-z0-9][a-z0-9-]*)\/(\d+)\/([A-Za-z0-9_-]+)\/([A-Za-z0-9._/-]+)$/.exec(
      pathname,
    );
  return match
    ? {
        target: `/api/studios/${match[1]}/revisions/${match[2]}/files/${match[4]}`,
        key: match[3],
      }
    : null;
}

// A Studio file through the frame route or the operator's file route.
function isStudioFile(pathname) {
  return (
    pathname.startsWith(STUDIO_FRAME_PREFIX) ||
    /^\/api\/studios\/[^/]+\/revisions\/[^/]+\/files\//.test(pathname)
  );
}

function validateBrowserRequest(request, port, developmentOrigins, pathname) {
  const match = /^(localhost|127\.0\.0\.1):(\d+)$/.exec(
    request.headers.host ?? "",
  );
  if (!match || Number(match[2]) !== port || match[2] !== String(port)) {
    return { ok: false, status: 421, message: "Misdirected Request" };
  }
  const requestOrigin = `http://${match[1]}:${port}`;
  const originHeader = request.headers.origin;
  const allowedOrigin =
    originHeader === requestOrigin ||
    (developmentOrigins !== null && developmentOrigins.includes(originHeader));

  // Opaque sandbox frames can load only the public offline renderer assets.
  // They never inherit the shell's authenticated API proxy access.
  if (
    isPanelAsset(pathname) &&
    (request.method === "GET" || request.method === "HEAD") &&
    (originHeader === undefined || originHeader === "null")
  )
    return { ok: true };

  // A Studio runs only inside the shell's frame, never as a top-level page.
  if (
    isStudioFile(pathname) &&
    request.headers["sec-fetch-dest"] === "document"
  )
    return { ok: false, status: 403, message: "Forbidden" };

  // Opaque-origin Studio frames load their own files cross-site; the frame
  // key in the path keeps other sites out.
  if (
    pathname.startsWith(STUDIO_FRAME_PREFIX) &&
    (request.method === "GET" || request.method === "HEAD") &&
    (originHeader === undefined || originHeader === "null" || allowedOrigin)
  )
    return { ok: true };

  const fetchSite = request.headers["sec-fetch-site"];
  if (fetchSite && fetchSite !== "same-origin" && fetchSite !== "none") {
    return { ok: false, status: 403, message: "Forbidden" };
  }

  if (originHeader && !allowedOrigin) {
    return { ok: false, status: 403, message: "Forbidden" };
  }

  if (request.method !== "GET" && request.method !== "HEAD" && !allowedOrigin) {
    return { ok: false, status: 403, message: "Forbidden" };
  }

  return { ok: true };
}

function isWorkspaceRoute(pathname) {
  return (
    /^\/(chat|projects|inbox|tasks|processes|workflows|executions|team-activity|agents|studios|experiments|learning|automations|brain|settings)(?:\/|$)/.test(
      pathname,
    ) &&
    !/[%\\]/.test(pathname) &&
    !pathname.split("/").some((part) => part === "." || part === "..") &&
    !pathname.split("/").at(-1).includes(".")
  );
}

async function serveAsset(request, response, pathname, assetsRoot) {
  let canonicalRoot;
  try {
    canonicalRoot = await realpath(assetsRoot);
  } catch {
    return sendText(response, 404, "Not Found");
  }
  let filePath = resolve(canonicalRoot, `.${pathname}`);
  if (pathname === "/") filePath = join(canonicalRoot, "index.html");
  let canonicalPath;
  try {
    canonicalPath = await realpath(filePath);
  } catch {
    if (!isWorkspaceRoute(pathname))
      return sendText(response, 404, "Not Found");
    try {
      canonicalPath = await realpath(join(canonicalRoot, "index.html"));
    } catch {
      return sendText(response, 404, "Not Found");
    }
  }

  if (!isInside(canonicalRoot, canonicalPath)) {
    return sendText(response, 404, "Not Found");
  }

  let fileInfo;
  try {
    fileInfo = await stat(canonicalPath);
    if (fileInfo.isDirectory()) {
      canonicalPath = await realpath(join(canonicalPath, "index.html"));
      fileInfo = await stat(canonicalPath);
    }
  } catch {
    return sendText(response, 404, "Not Found");
  }
  if (!fileInfo.isFile()) return sendText(response, 404, "Not Found");
  if (!isInside(canonicalRoot, canonicalPath))
    return sendText(response, 404, "Not Found");

  response.statusCode = 200;
  if (pathname === "/openui/panel.html") {
    response.setHeader(
      "content-security-policy",
      "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src blob:; img-src 'self' data:; connect-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'",
    );
    response.setHeader("x-frame-options", "SAMEORIGIN");
  }
  response.setHeader(
    "content-type",
    CONTENT_TYPES.get(extname(canonicalPath).toLowerCase()) ??
      "application/octet-stream",
  );
  response.setHeader("content-length", String(fileInfo.size));
  if (request.method === "HEAD") return response.end();

  const stream = createReadStream(canonicalPath);
  stream.once("error", () => {
    if (!response.headersSent) sendText(response, 500, "Internal Server Error");
    else response.destroy();
  });
  stream.pipe(response);
}

async function proxyRequest(
  request,
  response,
  target,
  pathname,
  { serverUrl, secret },
  { studioFrameKey = null } = {},
) {
  const studioFrame = studioFrameKey !== null;
  const bodyResult = await readBodyLimited(request);
  if (bodyResult.tooLarge) return sendText(response, 413, "Payload Too Large");
  if (bodyResult.error) return sendText(response, 400, "Bad Request");
  if (request.aborted || response.destroyed) return;

  const headers = forwardedRequestHeaders(request.headers);
  // Frame the buffered bytes explicitly: DELETE does not default to chunked bodies.
  headers["content-length"] = String(bodyResult.body.length);
  if (studioFrame) headers[STUDIO_FRAME_KEY_HEADER] = studioFrameKey;
  if (pathname !== "/healthz") {
    headers.authorization = createAuthorizationHeader(
      secret,
      request.method,
      pathname,
      bodyResult.body,
    );
  }

  const upstreamUrl = new URL(target, serverUrl);
  const upstreamRequest = httpRequest(upstreamUrl, {
    method: request.method,
    headers,
  });
  let upstreamResponse;
  const abortUpstream = () => {
    upstreamResponse?.destroy();
    upstreamRequest.destroy();
  };
  const cleanup = () => {
    request.off("aborted", abortUpstream);
    response.off("close", onClientClose);
  };
  const onClientClose = () => {
    if (!response.writableEnded) abortUpstream();
    cleanup();
  };

  request.once("aborted", abortUpstream);
  response.once("close", onClientClose);
  response.once("finish", cleanup);

  upstreamRequest.once("response", (upstream) => {
    upstreamResponse = upstream;
    response.statusCode = upstream.statusCode ?? 502;
    if (upstream.statusMessage) response.statusMessage = upstream.statusMessage;
    forwardedResponseHeaders(upstream.headers, response, studioFrame);
    upstream.once("error", () => {
      if (!response.headersSent) sendText(response, 502, "Bad Gateway");
      else response.destroy();
    });
    upstream.pipe(response);
  });
  upstreamRequest.once("error", () => {
    cleanup();
    if (request.aborted || response.destroyed || response.writableEnded) return;
    if (!response.headersSent) sendText(response, 502, "Bad Gateway");
    else response.destroy();
  });
  upstreamRequest.end(bodyResult.body);
}

function createAuthorizationHeader(secret, method, pathname, body) {
  const timestamp = String(Math.floor(Date.now() / 1000));
  const nonce = randomBytes(16).toString("hex");
  const bodyHash = createHash("sha256").update(body).digest("hex");
  const canonical = `${timestamp}:${nonce}:${method}:${pathname}:${bodyHash}`;
  const signature = createHmac("sha256", secret)
    .update(canonical)
    .digest("base64url");
  return `HMAC-SHA256 ${timestamp}.${nonce}.${signature}`;
}

function readBodyLimited(request) {
  const contentLength = request.headers["content-length"];
  if (contentLength && Number(contentLength) > MAX_BODY_BYTES) {
    request.resume();
    return Promise.resolve({ tooLarge: true });
  }

  return new Promise((resolveBody) => {
    const chunks = [];
    let size = 0;
    let finished = false;
    const finish = (result) => {
      if (finished) return;
      finished = true;
      resolveBody(result);
    };

    request.on("data", (chunk) => {
      if (finished) return;
      size += chunk.length;
      if (size > MAX_BODY_BYTES) {
        chunks.length = 0;
        finish({ tooLarge: true });
        return;
      }
      chunks.push(chunk);
    });
    request.once("end", () => finish({ body: Buffer.concat(chunks, size) }));
    request.once("aborted", () => finish({ error: true }));
    request.once("error", () => finish({ error: true }));
  });
}

function forwardedRequestHeaders(source) {
  const hopHeaders = new Set(HOP_BY_HOP_HEADERS);
  for (const token of (source.connection ?? "").split(",")) {
    if (token.trim()) hopHeaders.add(token.trim().toLowerCase());
  }
  hopHeaders.add("host");
  hopHeaders.add("content-length");
  hopHeaders.add("authorization");
  hopHeaders.add("cookie");
  hopHeaders.add(SESSION_HEADER);
  hopHeaders.add("sec-websocket-protocol");
  hopHeaders.add(CALLER_TOKEN_HEADER);
  hopHeaders.add("x-rushdino-task-token");

  const headers = {};
  for (const [name, value] of Object.entries(source)) {
    if (!hopHeaders.has(name)) headers[name] = value;
  }
  const protocols = (source["sec-websocket-protocol"] ?? "")
    .split(",")
    .map((value) => value.trim())
    .filter((value) => value && !value.startsWith(SESSION_PROTOCOL_PREFIX));
  if (protocols.length)
    headers["sec-websocket-protocol"] = protocols.join(", ");
  return headers;
}

function forwardedResponseHeaders(source, response, studioFrame) {
  const hopHeaders = new Set(HOP_BY_HOP_HEADERS);
  const gatewaySecurityHeaders = new Set([
    "cache-control",
    "content-security-policy",
    "referrer-policy",
    "x-content-type-options",
    "x-frame-options",
  ]);
  for (const token of (source.connection ?? "").split(",")) {
    if (token.trim()) hopHeaders.add(token.trim().toLowerCase());
  }
  for (const [name, value] of Object.entries(source)) {
    const normalizedName = name.toLowerCase();
    if (
      value !== undefined &&
      !hopHeaders.has(normalizedName) &&
      !gatewaySecurityHeaders.has(normalizedName) &&
      !normalizedName.startsWith("access-control-") &&
      normalizedName !== STUDIO_CSP_HEADER
    ) {
      response.setHeader(name, value);
    }
  }
  // Any Studio file, framed or opened directly, keeps its revision's policy.
  const studioPolicy = source[STUDIO_CSP_HEADER];
  if (studioPolicy || studioFrame) {
    response.setHeader(
      "content-security-policy",
      typeof studioPolicy === "string" ? studioPolicy : STUDIO_FALLBACK_POLICY,
    );
    response.setHeader("x-frame-options", "SAMEORIGIN");
  }
  // Studio frame responses are readable from any origin.
  if (studioFrame) response.setHeader("access-control-allow-origin", "*");
}

function isInside(root, target) {
  const pathFromRoot = relative(root, target);
  return (
    pathFromRoot !== ".." &&
    !pathFromRoot.startsWith(`..${sep}`) &&
    !pathFromRoot.startsWith(sep)
  );
}

function applySecurityHeaders(response) {
  response.setHeader("cache-control", "no-store");
  response.setHeader(
    "content-security-policy",
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
  );
  response.setHeader("x-content-type-options", "nosniff");
  response.setHeader("referrer-policy", "no-referrer");
  response.setHeader("x-frame-options", "DENY");
}

function sendText(response, status, text) {
  applySecurityHeaders(response);
  if (response.destroyed || response.writableEnded) return;
  response.statusCode = status;
  response.setHeader("content-type", "text/plain; charset=utf-8");
  response.end(text);
}

function readPort(value) {
  if (value === undefined || value === "") return DEFAULT_PORT;
  if (!/^\d+$/.test(value))
    throw new Error("RUSHDINO_WEB_PORT must be a port from 0 to 65535");
  const port = Number(value);
  if (!Number.isInteger(port) || port < 0 || port > 65535) {
    throw new Error("RUSHDINO_WEB_PORT must be a port from 0 to 65535");
  }
  return port;
}

function resolveServerUrl(value) {
  let serverUrl;
  try {
    serverUrl = new URL(value || DEFAULT_SERVER_URL);
  } catch {
    throw new Error("RUSHDINO_SERVER_URL must be a valid loopback HTTP URL");
  }

  const hostname =
    serverUrl.hostname.startsWith("[") && serverUrl.hostname.endsWith("]")
      ? serverUrl.hostname.slice(1, -1)
      : serverUrl.hostname;
  const isLoopback = isLoopbackHost(hostname);
  if (
    serverUrl.protocol !== "http:" ||
    !isLoopback ||
    serverUrl.username ||
    serverUrl.password ||
    serverUrl.pathname !== "/" ||
    serverUrl.search ||
    serverUrl.hash
  ) {
    throw new Error(
      "RUSHDINO_SERVER_URL must use HTTP and a loopback address (localhost, 127.0.0.0/8, or ::1) without a path",
    );
  }
  return serverUrl;
}

function resolveDevelopmentOrigins(value) {
  if (!value) return null;
  let origin;
  try {
    origin = new URL(value);
  } catch {
    throw new Error("RUSHDINO_WEB_DEV_ORIGIN must be a loopback HTTP origin");
  }
  const hostname =
    origin.hostname.startsWith("[") && origin.hostname.endsWith("]")
      ? origin.hostname.slice(1, -1)
      : origin.hostname;
  const isLoopback = isLoopbackHost(hostname);
  const port = origin.port ? Number(origin.port) : 80;
  if (
    origin.protocol !== "http:" ||
    !isLoopback ||
    origin.username ||
    origin.password ||
    origin.pathname !== "/" ||
    origin.search ||
    origin.hash ||
    !Number.isInteger(port) ||
    port < 1 ||
    port > 65535
  ) {
    throw new Error("RUSHDINO_WEB_DEV_ORIGIN must be a loopback HTTP origin");
  }
  const origins = [origin.origin];
  // Vite serves both loopback names, while its proxy rewrites Host to the gateway.
  if (hostname === "127.0.0.1" || hostname === "localhost") {
    const alias = new URL(origin);
    alias.hostname = hostname === "127.0.0.1" ? "localhost" : "127.0.0.1";
    origins.push(alias.origin);
  }
  return origins;
}

function isLoopbackHost(hostname) {
  const addressType = isIP(hostname);
  return (
    hostname.toLowerCase() === "localhost" ||
    (addressType === 4 && hostname.startsWith("127.")) ||
    (addressType === 6 && hostname.toLowerCase() === "::1")
  );
}

async function loadApiSecret(env) {
  const environmentSecret = env.RUSHDINO_API_SECRET;
  if (environmentSecret) return decodeSecret(environmentSecret);

  // Never fall back to os.homedir(): only an explicit runtime home may supply credentials.
  if (!env.RUSHDINO_HOME) return null;
  const credentialsPath = join(resolve(env.RUSHDINO_HOME), "credentials.toml");
  let source;
  try {
    source = await readFile(credentialsPath, "utf8");
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw new Error(`Could not read credentials from ${credentialsPath}`);
  }

  const secret = readTopLevelTomlString(source);
  return secret ? decodeSecret(secret) : null;
}

function decodeSecret(secret) {
  return /^[\da-f]+$/i.test(secret) && secret.length % 2 === 0
    ? Buffer.from(secret, "hex")
    : Buffer.from(secret, "utf8");
}

function readTopLevelTomlString(source) {
  for (const line of source.split(/\r?\n/)) {
    const uncommentedLine = stripTomlComment(line).trim();
    if (!uncommentedLine) continue;
    if (uncommentedLine.startsWith("[")) break;
    const assignment =
      /^(?:api_secret|"api_secret"|'api_secret')\s*=\s*(.*)$/.exec(
        uncommentedLine,
      );
    if (assignment) return parseTomlSingleLineString(assignment[1]);
  }
  return null;
}

function parseTomlSingleLineString(rawValue) {
  const value = stripTomlComment(rawValue).trim();
  if (value.length < 2)
    throw new Error("credentials.toml api_secret must be a quoted string");
  const quote = value[0];
  if ((quote !== '"' && quote !== "'") || value.at(-1) !== quote) {
    throw new Error(
      "credentials.toml api_secret must be a single-line quoted string",
    );
  }
  if (quote === "'") {
    const closeQuote = value.indexOf("'", 1);
    if (closeQuote !== value.length - 1)
      throw new Error(
        "credentials.toml api_secret has an invalid string value",
      );
    return value.slice(1, -1);
  }
  try {
    return JSON.parse(value);
  } catch {
    throw new Error("credentials.toml api_secret has an invalid string value");
  }
}

function stripTomlComment(text) {
  let quote = null;
  let escaped = false;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (escaped) {
      escaped = false;
      continue;
    }
    if (quote === '"' && char === "\\") {
      escaped = true;
      continue;
    }
    if (quote) {
      if (char === quote) quote = null;
      continue;
    }
    if (char === '"' || char === "'") quote = char;
    else if (char === "#") return text.slice(0, index);
  }
  return text;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  try {
    const server = await startGateway();
    const address = server.address();
    process.stdout.write(
      `RushDino web gateway listening on http://127.0.0.1:${address.port}\nOpen it with a launch link: rushdino open --url http://127.0.0.1:${address.port}\n`,
    );
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
