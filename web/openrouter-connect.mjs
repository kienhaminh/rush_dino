import { randomBytes } from "node:crypto";
import { request as httpRequest } from "node:http";

const CALLBACK_PATH = "/openrouter/callback";
const START_PATH = "/api/web/openrouter/connect/start";
const STATUS_PATH = "/api/web/openrouter/connect/status";
const CANCEL_PATH = "/api/web/openrouter/connect/cancel";
const RESULT_PATH = "/openrouter/connect/result";
const SESSION_TTL_MS = 5 * 60 * 1000;
const MAX_SESSIONS = 32;
const MAX_REQUEST_BODY_BYTES = 8 * 1024;
const MAX_UPSTREAM_BODY_BYTES = 64 * 1024;
const OPENROUTER_AUTH_ORIGIN = "https://openrouter.ai";
const OPENROUTER_AUTH_PATH = "/auth";

export function createOpenRouterConnectBridge({ serverUrl, signRequest }) {
  const sessions = new Map();
  const sessionsByState = new Map();
  let startsInFlight = 0;

  return {
    handlesApiPath(pathname) {
      return [START_PATH, STATUS_PATH, CANCEL_PATH].includes(pathname);
    },

    async handleApiRequest(request, response, target, port) {
      const { pathname } = splitTarget(target);
      if (pathname === START_PATH) {
        if (request.method !== "POST") {
          response.setHeader("allow", "POST");
          return sendText(response, 405, "Method Not Allowed");
        }
        return start(request, response, port);
      }
      if (pathname === STATUS_PATH) {
        if (request.method !== "GET") {
          response.setHeader("allow", "GET");
          return sendText(response, 405, "Method Not Allowed");
        }
        return status(response, target);
      }
      if (pathname === CANCEL_PATH) {
        if (request.method !== "POST") {
          response.setHeader("allow", "POST");
          return sendText(response, 405, "Method Not Allowed");
        }
        return cancel(request, response);
      }
      return sendText(response, 404, "Not Found");
    },

    async handleCallback(request, response, target, port) {
      const navigation = validateCallbackNavigation(request, port);
      if (!navigation.ok) {
        if (navigation.status === 405) response.setHeader("allow", "GET");
        return sendText(response, navigation.status, navigation.message);
      }

      const parsed = parseCallbackTarget(target);
      const denied = parsed.state ? false : isDenial(target);
      const record = parsed.state
        ? sessionsByState.get(parsed.state)
        : denied
          ? onlyWaitingOn(port)
          : null;
      if (!parsed.ok) {
        if (record?.status === "waiting" && !isExpired(record)) {
          consumeState(record);
          record.status = "failed";
          record.message = denied
            ? "OpenRouter sign-in was declined. Start again."
            : "OpenRouter sign-in could not be completed. Start again.";
          await cancelBackend(record.sessionId);
        }
        return redirectToResult(response);
      }

      if (!record || record.status !== "waiting" || isExpired(record)) {
        if (record && isExpired(record)) expire(record);
        return redirectToResult(response);
      }

      consumeState(record);
      record.completing = true;
      try {
        const result = await requestBackendJson(
          serverUrl,
          signRequest,
          "/api/providers/openrouter/connect/complete",
          {
            session_id: record.sessionId,
            redirect_url: `${record.callbackUrl}?${parsed.rawQuery}`,
          },
        );
        if (
          result.status !== "connected" ||
          result.profile_id !== record.profileId
        ) {
          throw new Error("invalid backend response");
        }
        record.status = "connected";
        record.message = undefined;
      } catch {
        record.status = "failed";
        record.message = record.cancelRequested
          ? "OpenRouter sign-in was cancelled."
          : "OpenRouter sign-in failed. Start again.";
      } finally {
        record.completing = false;
      }
      return redirectToResult(response);
    },

    handleResult(request, response, port) {
      const navigation = validateResultNavigation(request, port);
      if (!navigation.ok) {
        if (navigation.status === 405) response.setHeader("allow", "GET, HEAD");
        return sendText(response, navigation.status, navigation.message);
      }
      response.statusCode = 200;
      response.setHeader("content-type", "text/plain; charset=utf-8");
      if (request.method === "HEAD") return response.end();
      return response.end(
        "OpenRouter sign-in response received. You can return to RushDino.",
      );
    },
  };

  async function start(request, response, port) {
    const body = await readJsonBody(request);
    if (body.error) return sendText(response, body.status, body.message);
    if (!isEmptyObject(body.value)) {
      return sendText(response, 400, "Invalid request");
    }

    pruneExpired();
    if (sessions.size + startsInFlight >= MAX_SESSIONS) {
      return sendJson(response, 503, {
        message: "Too many OpenRouter sign-in sessions. Try again shortly.",
      });
    }

    const state = newRandomState();
    const callbackUrl = `http://localhost:${port}${CALLBACK_PATH}`;
    let clientGone = false;
    const onClientClose = () => {
      if (!response.writableEnded) clientGone = true;
    };
    request.once("aborted", onClientClose);
    response.once("close", onClientClose);
    startsInFlight += 1;
    let result;
    try {
      result = await requestBackendJson(
        serverUrl,
        signRequest,
        "/api/providers/openrouter/connect/start",
        { callback_url: callbackUrl, state },
      );
    } catch {
      if (!clientGone) {
        return sendJson(response, 502, {
          message: "OpenRouter sign-in could not be started.",
        });
      }
      return;
    } finally {
      startsInFlight -= 1;
      request.off("aborted", onClientClose);
      response.off("close", onClientClose);
    }

    const duplicateSession =
      isOpaqueId(result.session_id) && sessions.has(result.session_id);
    if (
      !isOpaqueId(result.session_id) ||
      !isOpaqueId(result.profile_id) ||
      !isTrustedAuthUrl(result.auth_url, callbackUrl, state) ||
      duplicateSession
    ) {
      if (isOpaqueId(result.session_id) && !duplicateSession) {
        await cancelBackend(result.session_id);
      }
      if (!clientGone) {
        return sendJson(response, 502, {
          message: "OpenRouter sign-in could not be started.",
        });
      }
      return;
    }

    if (clientGone || response.destroyed) {
      await cancelBackend(result.session_id);
      return;
    }

    const now = Date.now();
    const record = {
      sessionId: result.session_id,
      profileId: result.profile_id,
      state,
      callbackUrl,
      authUrl: result.auth_url,
      createdAt: now,
      status: "waiting",
      completing: false,
      cancelRequested: false,
    };
    sessions.set(record.sessionId, record);
    sessionsByState.set(state, record);
    return sendJson(response, 200, {
      session_id: record.sessionId,
      auth_url: record.authUrl,
    });
  }

  function status(response, target) {
    const query = parseSingleQueryValue(target, "session_id");
    if (!query.ok || !isOpaqueId(query.value)) {
      return sendJson(response, 400, { message: "Invalid request" });
    }
    const record = sessions.get(query.value);
    if (!record || isExpired(record)) {
      if (record) expire(record);
      return sendJson(response, 404, {
        status: "failed",
        message: "OpenRouter sign-in session expired. Start again.",
      });
    }
    const payload = { status: record.status };
    if (record.status === "connected") payload.profile_id = record.profileId;
    if (record.message) payload.message = record.message;
    return sendJson(response, 200, payload);
  }

  async function cancel(request, response) {
    const body = await readJsonBody(request);
    if (body.error) return sendText(response, body.status, body.message);
    if (
      !isPlainObject(body.value) ||
      Object.keys(body.value).length !== 1 ||
      !isOpaqueId(body.value.session_id)
    ) {
      return sendText(response, 400, "Invalid request");
    }

    const record = sessions.get(body.value.session_id);
    if (!record || isExpired(record)) {
      if (record) expire(record);
      return sendJson(response, 404, {
        status: "failed",
        message: "OpenRouter sign-in session expired. Start again.",
      });
    }
    if (record.status === "waiting") {
      consumeState(record);
      record.cancelRequested = true;
      if (!record.completing) {
        record.status = "failed";
        record.message = "OpenRouter sign-in was cancelled.";
      }
      await cancelBackend(record.sessionId);
    }
    return sendJson(response, 200, { status: "cancelled" });
  }

  async function cancelBackend(sessionId) {
    try {
      await requestBackendJson(
        serverUrl,
        signRequest,
        "/api/providers/openrouter/connect/cancel",
        { session_id: sessionId },
      );
    } catch {
      // The local session remains unusable even if backend cleanup fails.
    }
  }

  // OpenRouter drops the state when the user denies access, so a denial can
  // only be matched when exactly one sign-in waits on this callback.
  function onlyWaitingOn(port) {
    const callbackUrl = `http://localhost:${port}${CALLBACK_PATH}`;
    const waiting = [...sessionsByState.values()].filter(
      (record) =>
        record.status === "waiting" &&
        !record.completing &&
        record.callbackUrl === callbackUrl &&
        !isExpired(record),
    );
    return waiting.length === 1 ? waiting[0] : null;
  }

  function consumeState(record) {
    sessionsByState.delete(record.state);
  }

  function isExpired(record) {
    return (
      !record.completing && Date.now() - record.createdAt >= SESSION_TTL_MS
    );
  }

  function expire(record) {
    consumeState(record);
    sessions.delete(record.sessionId);
  }

  function pruneExpired() {
    for (const record of sessions.values()) {
      if (isExpired(record)) expire(record);
    }
  }
}

async function readJsonBody(request) {
  const contentLength = request.headers["content-length"];
  if (contentLength && Number(contentLength) > MAX_REQUEST_BODY_BYTES) {
    request.resume();
    return { error: true, status: 413, message: "Payload Too Large" };
  }

  const chunks = [];
  let size = 0;
  for await (const chunk of request) {
    size += chunk.length;
    if (size > MAX_REQUEST_BODY_BYTES) {
      request.resume();
      return { error: true, status: 413, message: "Payload Too Large" };
    }
    chunks.push(chunk);
  }
  if (size === 0) return { value: {} };
  try {
    return { value: JSON.parse(Buffer.concat(chunks, size).toString("utf8")) };
  } catch {
    return { error: true, status: 400, message: "Invalid request" };
  }
}

async function requestBackendJson(serverUrl, signRequest, pathname, value) {
  const body = Buffer.from(JSON.stringify(value));
  const headers = {
    accept: "application/json",
    "content-type": "application/json",
    "content-length": String(body.length),
  };
  const authorization = signRequest("POST", pathname, body);
  if (authorization) headers.authorization = authorization;

  return new Promise((resolve, reject) => {
    const upstreamRequest = httpRequest(
      new URL(pathname, serverUrl),
      { method: "POST", headers, timeout: 20_000 },
      (upstreamResponse) => {
        const chunks = [];
        let size = 0;
        upstreamResponse.on("data", (chunk) => {
          size += chunk.length;
          if (size > MAX_UPSTREAM_BODY_BYTES) {
            upstreamResponse.destroy();
            reject(new Error("backend response too large"));
            return;
          }
          chunks.push(chunk);
        });
        upstreamResponse.once("error", reject);
        upstreamResponse.once("end", () => {
          if (
            (upstreamResponse.statusCode ?? 500) < 200 ||
            (upstreamResponse.statusCode ?? 500) >= 300
          ) {
            reject(new Error("backend request failed"));
            return;
          }
          try {
            const parsed = JSON.parse(
              Buffer.concat(chunks, size).toString("utf8"),
            );
            if (!isPlainObject(parsed)) throw new Error("invalid response");
            resolve(parsed);
          } catch {
            reject(new Error("invalid backend response"));
          }
        });
      },
    );
    upstreamRequest.once("timeout", () => {
      upstreamRequest.destroy(new Error("backend request timed out"));
    });
    upstreamRequest.once("error", reject);
    upstreamRequest.end(body);
  });
}

function validateCallbackNavigation(request, port) {
  if (request.headers.host !== `localhost:${port}`) {
    return { ok: false, status: 421, message: "Misdirected Request" };
  }
  if (request.method !== "GET") {
    return { ok: false, status: 405, message: "Method Not Allowed" };
  }
  if (
    request.headers["sec-fetch-site"] !== "cross-site" ||
    request.headers["sec-fetch-mode"] !== "navigate" ||
    request.headers["sec-fetch-dest"] !== "document"
  ) {
    return { ok: false, status: 403, message: "Forbidden" };
  }
  const origin = request.headers.origin;
  if (origin && origin !== OPENROUTER_AUTH_ORIGIN) {
    return { ok: false, status: 403, message: "Forbidden" };
  }
  return { ok: true };
}

function validateResultNavigation(request, port) {
  if (request.headers.host !== `localhost:${port}`) {
    return { ok: false, status: 421, message: "Misdirected Request" };
  }
  if (request.method !== "GET" && request.method !== "HEAD") {
    return { ok: false, status: 405, message: "Method Not Allowed" };
  }
  if (
    request.headers["sec-fetch-mode"] !== "navigate" ||
    request.headers["sec-fetch-dest"] !== "document" ||
    !["cross-site", "same-origin", "none"].includes(
      request.headers["sec-fetch-site"],
    )
  ) {
    return { ok: false, status: 403, message: "Forbidden" };
  }
  const origin = request.headers.origin;
  if (
    origin &&
    origin !== OPENROUTER_AUTH_ORIGIN &&
    origin !== `http://localhost:${port}`
  ) {
    return { ok: false, status: 403, message: "Forbidden" };
  }
  return { ok: true };
}

function isDenial(target) {
  const queryAt = target.indexOf("?");
  if (queryAt < 0) return false;
  const params = new URLSearchParams(target.slice(queryAt + 1));
  return params.has("error") && !params.has("code") && !params.has("state");
}

function parseCallbackTarget(target) {
  const queryAt = target.indexOf("?");
  if (queryAt < 0) return { ok: false };
  const rawQuery = target.slice(queryAt + 1);
  if (!rawQuery || /%(?![\da-f]{2})/i.test(rawQuery)) {
    return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
  }

  const pairs = rawQuery.split("&");
  if (pairs.length !== 2) {
    return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
  }
  const values = new Map();
  for (const pair of pairs) {
    const separator = pair.indexOf("=");
    if (separator <= 0 || separator !== pair.lastIndexOf("=")) {
      return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
    }
    const key = pair.slice(0, separator);
    if (key !== "code" && key !== "state") {
      return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
    }
    let value;
    try {
      value = decodeURIComponent(
        pair.slice(separator + 1).replaceAll("+", "%20"),
      );
    } catch {
      return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
    }
    if (values.has(key) || !value) {
      return { ok: false, state: extractSingleRawValue(rawQuery, "state") };
    }
    values.set(key, value);
  }
  const code = values.get("code");
  const state = values.get("state");
  if (
    !code ||
    !/^[\x21-\x7e]{1,4096}$/.test(code) ||
    !state ||
    !/^[A-Za-z0-9_-]{43}$/.test(state)
  ) {
    return { ok: false, state };
  }
  return { ok: true, rawQuery, state };
}

function extractSingleRawValue(rawQuery, wantedKey) {
  if (!rawQuery) return undefined;
  const values = [];
  for (const pair of rawQuery.split("&")) {
    const separator = pair.indexOf("=");
    if (separator <= 0 || pair.slice(0, separator) !== wantedKey) continue;
    try {
      values.push(
        decodeURIComponent(pair.slice(separator + 1).replaceAll("+", "%20")),
      );
    } catch {
      return undefined;
    }
  }
  return values.length === 1 && /^[A-Za-z0-9_-]{43}$/.test(values[0])
    ? values[0]
    : undefined;
}

function parseSingleQueryValue(target, wantedKey) {
  const queryAt = target.indexOf("?");
  if (queryAt < 0) return { ok: false };
  const rawQuery = target.slice(queryAt + 1);
  if (!rawQuery || /%(?![\da-f]{2})/i.test(rawQuery)) return { ok: false };
  const pairs = rawQuery.split("&");
  if (pairs.length !== 1) return { ok: false };
  const separator = pairs[0].indexOf("=");
  if (
    separator <= 0 ||
    separator !== pairs[0].lastIndexOf("=") ||
    pairs[0].slice(0, separator) !== wantedKey
  ) {
    return { ok: false };
  }
  try {
    return {
      ok: true,
      value: decodeURIComponent(
        pairs[0].slice(separator + 1).replaceAll("+", "%20"),
      ),
    };
  } catch {
    return { ok: false };
  }
}

function isTrustedAuthUrl(value, callbackUrl, state) {
  if (typeof value !== "string") return false;
  try {
    const url = new URL(value);
    return (
      url.origin === OPENROUTER_AUTH_ORIGIN &&
      url.pathname === OPENROUTER_AUTH_PATH &&
      !url.username &&
      !url.password &&
      !url.hash &&
      url.searchParams.getAll("callback_url").length === 1 &&
      url.searchParams.get("callback_url") === callbackUrl &&
      url.searchParams.getAll("state").length === 1 &&
      url.searchParams.get("state") === state
    );
  } catch {
    return false;
  }
}

function newRandomState() {
  return randomBytes(32).toString("base64url");
}

function isOpaqueId(value) {
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(value);
}

function isPlainObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isEmptyObject(value) {
  return isPlainObject(value) && Object.keys(value).length === 0;
}

function splitTarget(target) {
  const queryAt = target.indexOf("?");
  return {
    pathname: queryAt < 0 ? target : target.slice(0, queryAt),
    search: queryAt < 0 ? "" : target.slice(queryAt),
  };
}

function redirectToResult(response) {
  response.statusCode = 303;
  response.setHeader("location", RESULT_PATH);
  response.setHeader("content-length", "0");
  return response.end();
}

function sendJson(response, status, value) {
  const body = Buffer.from(JSON.stringify(value));
  response.statusCode = status;
  response.setHeader("content-type", "application/json; charset=utf-8");
  response.setHeader("content-length", String(body.length));
  return response.end(body);
}

function sendText(response, status, value) {
  response.statusCode = status;
  response.setHeader("content-type", "text/plain; charset=utf-8");
  return response.end(value);
}
