// Repairs for Markdown mistakes models make, applied before rendering.

const DELIMITER_ROW = /^\|(?:\s*:?-+:?\s*\|)+$/;

/**
 * Gives a pipe-led table the blank line it needs above it. A title the model
 * ran into the header row, "Overview| Agent | Result |" over "|---|---|",
 * moves to its own line; a header row right under a paragraph or list item,
 * which Markdown would read as more of that text, gets a blank line before it.
 */
export function repairMarkdown(text: string): string {
  const lines = text.split(/\r?\n/);
  for (let index = 0; index < lines.length - 1; index++) {
    const line = lines[index]!.trim();
    if (!DELIMITER_ROW.test(lines[index + 1]!.trim())) continue;
    if (line.startsWith("|")) {
      const above = lines[index - 1]?.trim();
      if (above && !above.startsWith("|")) {
        lines.splice(index, 0, "");
        index += 1;
      }
      continue;
    }
    const columns = lines[index + 1]!.trim().split("|").length - 2;
    const pipe = line.indexOf("|");
    const header = line.slice(pipe).replace(/\|$/, "");
    if (pipe <= 0 || header.split("|").length - 1 !== columns) continue;
    lines.splice(index, 1, line.slice(0, pipe).trim(), "", line.slice(pipe));
    index += 2;
  }
  return lines.join("\n");
}
