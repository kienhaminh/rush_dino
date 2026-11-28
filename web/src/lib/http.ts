import { sessionHeaders } from "./browserSession";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    /** The server's refusal code, such as `project_needs_review`. */
    readonly code?: string,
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
    throw new ApiError(
      rawErrorMessage(data, response.status),
      response.status,
      refusalCode(data),
    );
  return data as T;
}

/** A GET whose answer is bytes, such as an image, sent with the same session headers as `request`. */
export async function requestBlob(
  path: string,
  { signal }: { signal?: AbortSignal } = {},
): Promise<Blob> {
  const response = await fetch(path, {
    signal,
    cache: "no-store",
    credentials: "omit",
    redirect: "error",
    headers: sessionHeaders(path),
  });
  if (!response.ok) {
    const text = await response.text();
    let data: unknown = text;
    try {
      data = text ? JSON.parse(text) : null;
    } catch {
      // A plain-text refusal stays as it came.
    }
    throw new ApiError(
      rawErrorMessage(data, response.status),
      response.status,
      refusalCode(data),
    );
  }
  return response.blob();
}

function refusalCode(data: unknown): string | undefined {
  if (!data || typeof data !== "object") return undefined;
  const code = (data as Record<string, unknown>).code;
  return typeof code === "string" ? code : undefined;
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
