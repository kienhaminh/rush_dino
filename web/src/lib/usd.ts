const usd = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  minimumFractionDigits: 2,
  maximumFractionDigits: 4,
});

/** Formats USD without rounding sub-cent costs away (`$0.045`, not `$0.04`). */
export function formatUsd(value: number): string {
  return usd.format(value);
}
