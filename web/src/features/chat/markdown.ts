// Block parsing for chat Markdown, kept apart from the components.

export type BlockPart =
  | { type: "heading"; level: number; content: string }
  | { type: "paragraph"; content: string }
  | { type: "codeblock"; language?: string; content: string }
  | { type: "list"; ordered: boolean; items: string[] };

export function parseMarkdown(text: string): BlockPart[] {
  const blocks: BlockPart[] = [];
  const lines = text.split(/\r?\n/);
  let inCode = false;
  let codeLang = "";
  let codeLines: string[] = [];
  let currentList: string[] = [];
  let currentOrdered = false;
  let currentParagraph: string[] = [];

  const flushParagraph = () => {
    if (currentParagraph.length > 0) {
      blocks.push({
        type: "paragraph",
        content: currentParagraph.join("\n"),
      });
      currentParagraph = [];
    }
  };

  const flushList = () => {
    if (currentList.length > 0) {
      blocks.push({
        type: "list",
        ordered: currentOrdered,
        items: [...currentList],
      });
      currentList = [];
    }
  };

  for (const line of lines) {
    if (line.startsWith("```")) {
      if (inCode) {
        blocks.push({
          type: "codeblock",
          language: codeLang || undefined,
          content: codeLines.join("\n"),
        });
        inCode = false;
        codeLines = [];
        codeLang = "";
      } else {
        flushParagraph();
        flushList();
        inCode = true;
        codeLang = line.slice(3).trim();
      }
      continue;
    }

    if (inCode) {
      codeLines.push(line);
      continue;
    }

    const trimmed = line.trim();
    if (!trimmed) {
      flushParagraph();
      flushList();
      continue;
    }

    const heading = /^ {0,3}(#{1,6})[ \t]+(.+)$/.exec(line);
    if (heading) {
      flushParagraph();
      flushList();
      blocks.push({
        type: "heading",
        level: heading[1]!.length,
        content: heading[2]!.replace(/[ \t]+#+[ \t]*$/, "").trim(),
      });
      continue;
    }

    const item = /^(?:([-*])|\d{1,3}[.)])[ \t]+(.*)$/.exec(trimmed);
    if (item) {
      const ordered = !item[1];
      flushParagraph();
      if (currentList.length > 0 && ordered !== currentOrdered) flushList();
      currentOrdered = ordered;
      currentList.push(item[2]!);
      continue;
    }

    if (currentList.length > 0) {
      flushList();
    }

    currentParagraph.push(line);
  }

  if (inCode) {
    blocks.push({
      type: "codeblock",
      language: codeLang || undefined,
      content: codeLines.join("\n"),
    });
  }
  flushParagraph();
  flushList();

  return blocks;
}

/** A link's text without the emphasis or code marks the model put inside it. */
export function linkLabel(label: string): string {
  return label.replace(/\*\*|__|`/g, "").trim();
}

/** Plain text split around bare web links, which the model often leaves unformatted. */
export function splitUrls(text: string): (string | { url: string })[] {
  const pieces: (string | { url: string })[] = [];
  let last = 0;
  for (const match of text.matchAll(/https?:\/\/[^\s<>"'`]+/g)) {
    // Closing punctuation belongs to the sentence, not the link.
    const url = match[0].replace(/[).,;:!?\]]+$/, "");
    const start = match.index;
    if (start > last) pieces.push(text.slice(last, start));
    pieces.push({ url });
    last = start + url.length;
  }
  if (last < text.length) pieces.push(text.slice(last));
  return pieces;
}
