const ACRONYMS = new Set(["gpt", "glm", "ai", "vl", "xl"]);
const BRANDS: Record<string, string> = {
  deepseek: "DeepSeek",
  minimax: "MiniMax",
  openai: "OpenAI",
  xai: "xAI",
};

/** The model's readable name: the provider's own name when it sends one,
 * else one made from the ID ("claude-sonnet-4-5-20250929" → "Claude Sonnet 4.5"). */
export function modelDisplayName(id: string, name?: string | null): string {
  // OpenRouter prefixes its names with the vendor: "Google: Gemini 2.5 Pro".
  if (name?.trim()) return name.trim().replace(/^[^:]{1,30}:\s+/, "");
  const base = id.slice(id.lastIndexOf("/") + 1);
  const [stem = base, tag] = base.split(":", 2);
  const words = stem
    .replace(/[-_]\d{8}$/, "")
    .replace(/[-_](latest)$/, "")
    .split(/[-_\s]+/)
    .filter(Boolean);
  const out: string[] = [];
  for (const word of words) {
    const prev = out[out.length - 1];
    // A run of bare numbers is one version: "4-5" → "4.5".
    if (/^\d+$/.test(word) && prev && /^\d+(\.\d+)*$/.test(prev)) {
      out[out.length - 1] = `${prev}.${word}`;
      continue;
    }
    const lower = word.toLowerCase();
    out.push(
      BRANDS[lower] ??
        (ACRONYMS.has(lower)
          ? word.toUpperCase()
          : word.charAt(0).toUpperCase() + word.slice(1)),
    );
  }
  const label = out.join(" ") || id;
  return tag ? `${label} (${tag.toUpperCase()})` : label;
}
