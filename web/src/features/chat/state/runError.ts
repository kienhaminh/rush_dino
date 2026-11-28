/**
 * The readable part of a run error: a provider's JSON body is cut down to its
 * first `message`, so a rate limit reads as one sentence, not the raw payload.
 */
export function shortRunError(error: string): string {
  const message = /"message"\s*:\s*"((?:[^"\\]|\\.)*)"/.exec(error)?.[1];
  if (message) return message.replace(/\\"/g, '"');
  const body = error.search(/[{[]/);
  return (body > 0 ? error.slice(0, body) : error).replace(/[\s:]+$/, "");
}
