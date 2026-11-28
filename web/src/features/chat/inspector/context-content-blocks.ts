export type ContextBlock = { title?: string; body: string; schema?: string };

export function contextBlocks(label: string, content: string): ContextBlock[] {
  if (label === "Tool definitions") {
    const blocks: ContextBlock[] = [];
    let pending: string[] = [];
    for (const line of content.split("\n")) {
      pending.push(line);
      if (!line.startsWith("{")) continue;
      try {
        const schema: unknown = JSON.parse(line);
        if (!schema || typeof schema !== "object" || Array.isArray(schema))
          continue;
        const text = pending.slice(0, -1).join("\n").trim();
        const newline = text.indexOf("\n");
        const name = text.slice(0, newline);
        if (newline < 0 || !/^[\w.-]+$/.test(name)) continue;
        blocks.push({
          title: name,
          body: text.slice(newline + 1),
          schema: JSON.stringify(schema, null, 2),
        });
        pending = [];
      } catch {
        /* A partial schema stays visible as text. */
      }
    }
    const rest = pending.join("\n").trim();
    if (rest) blocks.push({ body: rest });
    return blocks;
  }
  if (["Messages", "Attached context", "Tool results"].includes(label)) {
    const blocks: ContextBlock[] = [];
    let current: ContextBlock = { body: "" };
    let fence: string | undefined;
    const lines = content.split("\n");
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i]!;
      const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
      if (
        marker &&
        (!fence || (marker[0] === fence[0] && marker.length >= fence.length))
      ) {
        fence = fence ? undefined : marker;
      }
      if (
        !fence &&
        /^(User|Assistant|Tool|System)$/.test(line) &&
        (i === 0 || lines[i - 1] === "") &&
        lines[i + 1] === ""
      ) {
        if (current.body.trim() || current.title)
          blocks.push({ ...current, body: current.body.trim() });
        current = { title: line, body: "" };
      } else {
        current.body += line + "\n";
      }
    }
    if (current.body.trim() || current.title)
      blocks.push({ ...current, body: current.body.trim() });
    return blocks;
  }
  return [{ body: content }];
}

/** Only complete standalone JSON is formatted; code examples and partial values stay intact. */
export function formatContextText(content: string): string {
  let fence: string | undefined;
  return content
    .split("\n")
    .map((line) => {
      const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
      if (
        marker &&
        (!fence || (marker[0] === fence[0] && marker.length >= fence.length))
      ) {
        fence = fence ? undefined : marker;
        return line;
      }
      if (!fence && /^[[{]/.test(line.trim())) {
        try {
          const value: unknown = JSON.parse(line);
          if (value && typeof value === "object")
            return "\n```json\n" + JSON.stringify(value, null, 2) + "\n```\n";
        } catch {
          /* Truncated content stays visible. */
        }
      }
      return line;
    })
    .join("\n");
}
