export const REPO_URL = "https://github.com/kienhaminh/rush_dino";
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;

export function GitHubIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" fill="currentColor" className={className} aria-hidden>
      <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
    </svg>
  );
}

export function DownloadIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" className={className} aria-hidden>
      <path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3 13.5h10" />
    </svg>
  );
}

export function DownloadSoon({ size = "lg" }: { size?: "lg" | "md" }) {
  return (
    <button
      type="button"
      aria-disabled
      title="The Mac download is coming soon"
      className={`inline-flex cursor-not-allowed items-center gap-2.5 rounded-xl border border-line-strong bg-surface font-semibold text-fg-muted ${
        size === "lg" ? "h-12 pr-2 pl-4" : "h-10 pr-1.5 pl-3.5 text-sm"
      }`}
    >
      <DownloadIcon className="size-[18px]" />
      Download for Mac
      <span className="rounded-lg bg-accent-surface px-2 py-1 text-[12px] font-semibold text-accent-text">Coming soon</span>
    </button>
  );
}
