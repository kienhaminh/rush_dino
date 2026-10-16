/** Parses an optional USD budget: `null` when blank, `undefined` when invalid. */
export function parseBudgetUsd(text: string): number | null | undefined {
  const trimmed = text.trim().replace(/^\$/, "");
  if (!trimmed) return null;
  const value = Number(trimmed);
  return Number.isFinite(value) && value > 0 ? value : undefined;
}

export function formatUsd(value: number): string {
  return `$${value.toFixed(2)}`;
}
