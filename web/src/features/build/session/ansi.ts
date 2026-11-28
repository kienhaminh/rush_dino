// ANSI colour and style codes in a background process's output, turned into styled text runs
// (docs/features/spaces.md, Workspace tabs). Only SGR codes are kept; every other escape is
// dropped so the output stays a plain log.

export interface AnsiStyle {
  /** A CSS colour: a theme variable for the 16 basic colours, `rgb()` otherwise. */
  fg?: string;
  bg?: string;
  bold?: boolean;
  dim?: boolean;
  italic?: boolean;
  underline?: boolean;
  inverse?: boolean;
}

export interface AnsiSegment extends AnsiStyle {
  text: string;
}

// The 16 basic colours read the theme's tokens, so they follow light and dark; a bright colour
// is drawn as its plain one.
const BASIC = [
  "var(--text-subtle)", // black
  "var(--destructive)", // red
  "var(--success)", // green
  "var(--attention)", // yellow
  "var(--accent-foreground)", // blue
  "var(--syntax-keyword)", // magenta
  "var(--chart-1)", // cyan
  "var(--foreground)", // white
];

const CUBE = [0, 95, 135, 175, 215, 255];

/** The xterm 256-colour table, for indexes past the 16 basic colours. */
function color256(index: number | undefined): string | undefined {
  if (
    index === undefined ||
    !Number.isInteger(index) ||
    index < 0 ||
    index > 255
  )
    return undefined;
  if (index < 16) return BASIC[index % 8];
  if (index < 232) {
    const n = index - 16;
    const r = CUBE[Math.floor(n / 36)];
    const g = CUBE[Math.floor(n / 6) % 6];
    const b = CUBE[n % 6];
    return `rgb(${r}, ${g}, ${b})`;
  }
  const level = 8 + (index - 232) * 10;
  return `rgb(${level}, ${level}, ${level})`;
}

function byte(value: number | undefined): number | undefined {
  return value !== undefined &&
    Number.isInteger(value) &&
    value >= 0 &&
    value <= 255
    ? value
    : undefined;
}

/** Applies one SGR parameter list to `style`, in place. */
function applySgr(style: AnsiStyle, params: number[]) {
  if (params.length === 0) params = [0];
  for (let i = 0; i < params.length; i++) {
    const code = params[i] ?? 0;
    if (code === 0) {
      for (const key of Object.keys(style) as (keyof AnsiStyle)[])
        delete style[key];
    } else if (code === 1) style.bold = true;
    else if (code === 2) style.dim = true;
    else if (code === 3) style.italic = true;
    else if (code === 4) style.underline = true;
    else if (code === 7) style.inverse = true;
    else if (code === 22) {
      delete style.bold;
      delete style.dim;
    } else if (code === 23) delete style.italic;
    else if (code === 24) delete style.underline;
    else if (code === 27) delete style.inverse;
    else if (code >= 30 && code <= 37) style.fg = BASIC[code - 30];
    else if (code >= 90 && code <= 97) style.fg = BASIC[code - 90];
    else if (code === 39) delete style.fg;
    else if (code >= 40 && code <= 47) style.bg = BASIC[code - 40];
    else if (code >= 100 && code <= 107) style.bg = BASIC[code - 100];
    else if (code === 49) delete style.bg;
    else if (code === 38 || code === 48) {
      const key = code === 38 ? "fg" : "bg";
      let color: string | undefined;
      if (params[i + 1] === 5) {
        color = color256(params[i + 2]);
        i += 2;
      } else if (params[i + 1] === 2) {
        const [r, g, b] = [params[i + 2], params[i + 3], params[i + 4]].map(
          byte,
        );
        if (r !== undefined && g !== undefined && b !== undefined)
          color = `rgb(${r}, ${g}, ${b})`;
        i += 4;
      } else {
        // An unknown colour form: the rest of the list cannot be read safely.
        return;
      }
      if (color) style[key] = color;
    }
  }
}

/** The end of an escape sequence starting at `start` (the ESC), and its SGR parameters if any. */
function readEscape(
  line: string,
  start: number,
): { end: number; sgr?: number[] } {
  const kind = line[start + 1];
  if (kind === "[") {
    // CSI: parameter and intermediate bytes, then one final byte in @–~.
    let i = start + 2;
    while (
      i < line.length &&
      line.charCodeAt(i) >= 0x20 &&
      line.charCodeAt(i) <= 0x3f
    )
      i++;
    while (
      i < line.length &&
      line.charCodeAt(i) >= 0x20 &&
      line.charCodeAt(i) <= 0x2f
    )
      i++;
    if (i >= line.length) return { end: line.length };
    const final = line[i];
    const body = line.slice(start + 2, i);
    if (final === "m" && /^[\d;:]*$/.test(body)) {
      const sgr =
        body === ""
          ? []
          : body.split(/[;:]/).map((part) => (part === "" ? 0 : Number(part)));
      return { end: i + 1, sgr };
    }
    return { end: i + 1 };
  }
  if (kind === "]") {
    // OSC: up to BEL or ST (ESC \).
    for (let i = start + 2; i < line.length; i++) {
      if (line[i] === "\u0007") return { end: i + 1 };
      if (line[i] === "\u001b" && line[i + 1] === "\\") return { end: i + 2 };
    }
    return { end: line.length };
  }
  // Any other escape: ESC and the byte after it.
  return { end: Math.min(line.length, start + 2) };
}

function sameStyle(a: AnsiStyle, b: AnsiStyle): boolean {
  return (
    a.fg === b.fg &&
    a.bg === b.bg &&
    a.bold === b.bold &&
    a.dim === b.dim &&
    a.italic === b.italic &&
    a.underline === b.underline &&
    a.inverse === b.inverse
  );
}

/**
 * Splits each output line into styled runs, carrying the style from one line to the next as a
 * terminal does. `state` lets a caller continue from lines it parsed earlier.
 */
export function parseAnsiLines(
  lines: readonly string[],
  state: AnsiStyle = {},
): AnsiSegment[][] {
  const style: AnsiStyle = { ...state };
  const out: AnsiSegment[][] = [];
  for (const line of lines) {
    const segments: AnsiSegment[] = [];
    let text = "";
    let textStyle: AnsiStyle = { ...style };
    const flush = () => {
      if (text) segments.push({ text, ...textStyle });
      text = "";
    };
    let i = 0;
    while (i < line.length) {
      const ch = line.charAt(i);
      if (ch === "\u001b") {
        const { end, sgr } = readEscape(line, i);
        if (sgr) {
          applySgr(style, sgr);
          if (!sameStyle(style, textStyle)) {
            flush();
            textStyle = { ...style };
          }
        }
        i = end;
        continue;
      }
      // Other control characters (a carriage return, a bell) are not shown.
      if (ch.charCodeAt(0) < 0x20 && ch !== "\t") {
        i++;
        continue;
      }
      text += ch;
      i++;
    }
    flush();
    out.push(segments);
  }
  for (const key of Object.keys(state) as (keyof AnsiStyle)[])
    delete state[key];
  Object.assign(state, style);
  return out;
}
