import { sessionHeaders } from "./browserSession";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

type RequestOptions = {
  method?: "GET" | "POST" | "PATCH" | "PUT" | "DELETE";
  body?: unknown;
  /** A raw UTF-8 body, sent instead of `body` as JSON. */
  text?: string;
  signal?: AbortSignal;
  /** Lets the request finish after the page unloads. */
  keepalive?: boolean;
};

export async function request<T>(
  path: string,
  { method = "GET", body, text: raw, signal, keepalive }: RequestOptions = {},
): Promise<T> {
  const sent =
    raw !== undefined
      ? { type: "text/plain; charset=utf-8", data: raw }
      : body !== undefined
        ? { type: "application/json", data: JSON.stringify(body) }
        : undefined;
  const response = await fetch(path, {
    method,
    signal,
    keepalive,
    cache: "no-store",
    credentials: "omit",
    redirect: "error",
    headers: {
      ...sessionHeaders(path),
      ...(sent && { "Content-Type": sent.type }),
    },
    body: sent?.data,
  });
  const text = await response.text();
  let data: unknown;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!response.ok)
    throw new ApiError(errorMessage(data, response.status), response.status);
  return data as T;
}

function errorMessage(data: unknown, status: number): string {
  return readableError(rawErrorMessage(data, status));
}

function rawErrorMessage(data: unknown, status: number): string {
  if (typeof data === "string" && data) return data;
  if (data && typeof data === "object") {
    const record = data as Record<string, unknown>;
    if (typeof record.error === "string") return record.error;
    if (typeof record.message === "string") return record.message;
    if (
      record.error &&
      typeof record.error === "object" &&
      "message" in record.error &&
      typeof record.error.message === "string"
    )
      return record.error.message;
  }
  return `Request failed (${status})`;
}

export const segment = encodeURIComponent;
export const messageOf = (error: unknown) =>
  error instanceof Error
    ? error.message
    : "Something went wrong. Please try again.";

/** Turns a stored attempt error code into words a person can act on. */
export function readableError(message: string): string {
  if (message === "child_recovery_required")
    return "A Workflow in this Task has an unfinished or uncertain run. Open the Workflow and settle it, then resume the Task.";
  return message;
}
