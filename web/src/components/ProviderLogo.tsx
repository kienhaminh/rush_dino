// Provider marks; neutral ones are black and invert in dark appearance.
const providerLogos: Record<string, { src: string; neutral?: boolean }> = {
  anthropic: { src: "/providers/claude-color.svg" },
  antigravity: { src: "/providers/antigravity.svg", neutral: true },
  openai: { src: "/providers/openai.svg", neutral: true },
  opencode: { src: "/providers/opencode.svg", neutral: true },
  openrouter: { src: "/providers/openrouter.svg", neutral: true },
  vercel: { src: "/providers/vercel.svg", neutral: true },
  typesafe: { src: "/providers/typesafe.png" },
};

export function ProviderLogo({
  kind,
  size = 16,
}: {
  kind: string;
  size?: 16 | 20;
}) {
  const logo = providerLogos[kind];
  return logo ? (
    <img
      className="block shrink-0 object-contain dark:data-[neutral=true]:invert"
      src={logo.src}
      data-neutral={logo.neutral || undefined}
      width={size}
      height={size}
      alt=""
    />
  ) : null;
}
