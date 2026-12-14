export const REPO_URL = "https://github.com/kienhaminh/rush_dino";
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;
export const RELEASES_URL = `${REPO_URL}/releases`;
export const DOCS_URL = "https://docs.rushdino.app";

/** Small external-link arrow (Lucide arrow-up-right). */
export function ExternalArrow({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={13}
      height={13}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className={className}
    >
      <path d="M7 7h10v10" />
      <path d="M7 17 17 7" />
    </svg>
  );
}

/** GitHub's mark (Primer Octicons mark-github-24, MIT). */
export function GitHubMark({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="currentColor" className={className} aria-hidden>
      <path d="M10.226 17.284c-2.965-.36-5.054-2.493-5.054-5.256 0-1.123.404-2.336 1.078-3.144-.292-.741-.247-2.314.09-2.965.898-.112 2.111.36 2.83 1.01.853-.269 1.752-.404 2.853-.404 1.1 0 1.999.135 2.807.382.696-.629 1.932-1.1 2.83-.988.315.606.36 2.179.067 2.942.72.854 1.101 2 1.101 3.167 0 2.763-2.089 4.852-5.098 5.234.763.494 1.28 1.572 1.28 2.807v2.336c0 .674.561 1.056 1.235.786 4.066-1.55 7.255-5.615 7.255-10.646C23.5 6.188 18.334 1 11.978 1 5.62 1 .5 6.188.5 12.545c0 4.986 3.167 9.12 7.435 10.669.606.225 1.19-.18 1.19-.786V20.63a2.9 2.9 0 0 1-1.078.224c-1.483 0-2.359-.808-2.987-2.313-.247-.607-.517-.966-1.034-1.033-.27-.023-.359-.135-.359-.27 0-.27.45-.471.898-.471.652 0 1.213.404 1.797 1.235.45.651.921.943 1.483.943.561 0 .92-.202 1.437-.719.382-.381.674-.718.944-.943" />
    </svg>
  );
}

/** The page's one primary action (indigo, as in the app): the source on GitHub. */
export function GitHubButton({ className }: { className?: string }) {
  return (
    <a
      href={REPO_URL}
      className={`inline-flex h-11 items-center gap-2.5 rounded-[10px] bg-accent px-5 text-[15px] font-semibold text-on-accent transition-colors duration-150 hover:bg-accent-hover ${className ?? ""}`}
    >
      <GitHubMark className="size-[18px]" />
      View on GitHub
    </a>
  );
}

/** The Mac download isn't published yet, so the control says so and does nothing. `dark` sits on the closing band. */
export function DownloadSoon({ tone }: { tone?: "dark" }) {
  const dark = tone === "dark";
  return (
    <span
      aria-disabled
      title="The Mac app isn't released yet"
      className={`inline-flex h-11 cursor-default items-center gap-2.5 rounded-[10px] pr-2 pl-4 text-[15px] font-semibold ${dark ? "bg-white/10 text-white/75" : "bg-tonal text-fg-muted"}`}
    >
      Download for Mac
      <span
        className={`rounded-[6px] px-2 py-1 text-[12px] font-semibold ${dark ? "bg-[#5B5BD6]/30 text-[#C3C8FF]" : "bg-accent-surface text-accent-text"}`}
      >
        Coming soon
      </span>
    </span>
  );
}
