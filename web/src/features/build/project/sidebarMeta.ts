import type { BuildRepo, BuildSession } from "../api";

export type PinnedItem =
  | { repo: BuildRepo; session?: undefined }
  | { session: BuildSession; repo?: undefined };

/** Newest first by last update. */
export function compareLatestSessions(a: BuildSession, b: BuildSession): number {
  const aTime = Date.parse(a.updatedAt);
  const bTime = Date.parse(b.updatedAt);
  if (Number.isFinite(aTime) && Number.isFinite(bTime) && aTime !== bTime) {
    return bTime - aTime;
  }
  return b.updatedAt.localeCompare(a.updatedAt);
}
