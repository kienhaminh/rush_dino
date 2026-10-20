/** Inline pieces of an answer, in reading order. */
export type AnswerToken =
  | { kind: "word"; text: string; bold: boolean; code: boolean }
  | { kind: "space" }
  | { kind: "cite"; sources: number[] };

export type AnswerBlock = { list: boolean; items: AnswerToken[][] };

function inline(text: string): AnswerToken[] {
  const tokens: AnswerToken[] = [];
  let bold = false;
  for (const part of text.split(/(\*\*|`[^`]+`|\[\d+(?:,\s*\d+)*\]|\s+)/)) {
    if (!part) continue;
    if (part === "**") bold = !bold;
    else if (/^\s+$/.test(part)) tokens.push({ kind: "space" });
    else if (part.startsWith("`") && part.endsWith("`") && part.length > 1)
      tokens.push({ kind: "word", text: part.slice(1, -1), bold, code: true });
    else if (/^\[\d/.test(part))
      tokens.push({
        kind: "cite",
        sources: part
          .slice(1, -1)
          .split(",")
          .map((id) => Number(id.trim()) - 1),
      });
    else tokens.push({ kind: "word", text: part, bold, code: false });
  }
  return tokens;
}

/**
 * Blank lines make paragraphs, lines starting with "- " a list. Inline:
 * **bold**, `code`, and [1] or [1,3] to cite sources (1-based).
 */
export function parseAnswer(text: string): AnswerBlock[] {
  return text
    .trim()
    .split(/\n{2,}/)
    .map((block) => {
      const lines = block.split("\n");
      const list = lines.every((line) => line.startsWith("- "));
      return {
        list,
        items: list
          ? lines.map((line) => inline(line.slice(2)))
          : [inline(lines.join(" "))],
      };
    });
}

/** How many words and citations the answer reveals one by one. */
export function answerLength(text: string): number {
  return parseAnswer(text)
    .flatMap((block) => block.items.flat())
    .filter((token) => token.kind !== "space").length;
}
