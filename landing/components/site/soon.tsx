export function Soon({ className }: { className?: string }) {
  return (
    <span
      className={`inline-flex h-[19px] shrink-0 items-center rounded-full border border-line-strong bg-surface px-2 align-middle text-[11px] leading-none font-semibold text-fg-muted ${className ?? ""}`}
    >
      Soon
    </span>
  );
}
