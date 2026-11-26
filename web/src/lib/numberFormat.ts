/**
 * Parses a numeric form string produced by `NumberInput`, stripping grouping
 * separators, currency/percent affixes, and surrounding whitespace.
 */
export function parseFormattedNumber(
  raw: FormDataEntryValue | string | null | undefined,
): number | null {
  if (typeof raw !== "string") return null;
  const cleaned = raw.replace(/[$,%\s]/g, "").trim();
  if (!cleaned) return null;
  const parsed = Number(cleaned);
  return Number.isFinite(parsed) ? parsed : null;
}
