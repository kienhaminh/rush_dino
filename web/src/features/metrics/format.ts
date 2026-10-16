export const number = (v: number | null | undefined) =>
  v == null
    ? "—"
    : new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }).format(v);
export const compact = (v: number) =>
  new Intl.NumberFormat(undefined, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(v);
export const money = (v: number) =>
  new Intl.NumberFormat(undefined, {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: 2,
    maximumFractionDigits: v > 0 && v < 1 ? 4 : 2,
  }).format(v);
export const percent = (v: number | null) =>
  v == null ? "—" : `${number(v * 100)}%`;
export const duration = (v: number | null) =>
  v == null
    ? "—"
    : v >= 1000
      ? `${number(v / 1000)} s`
      : `${number(Math.round(v))} ms`;
export const label = (v: string) =>
  v
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll("_", " ")
    .replace(/\b\w/g, (c) => c.toUpperCase());
export const dateTime = (v: string | null) =>
  v ? new Date(v).toLocaleString() : "—";
export const color = (n: number) => `var(--metric-series-${n})`;
/** A cost total that says when some or all of its requests had no price. */
export const pricedCost = (
  usd: number,
  unpriced: number,
  requests: number,
) => ({
  value:
    requests > 0 && unpriced >= requests ? "Price unavailable" : money(usd),
  note: unpriced > 0 ? `${number(unpriced)} unpriced` : null,
});
