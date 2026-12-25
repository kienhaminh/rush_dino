// Tells where the words of a slide lie and how they look, and takes them out of the picture that
// is made of it next, so that PowerPoint can hold them as text over what is behind them. Runs as
// the body of an async function in the app's own world and answers JSON (`models/export/pptx.rs`).
//
// Words PowerPoint cannot lay out the same way stay in the picture: turned or upright ones,
// those filled with a gradient, and those something lies over.
const WIDTH = innerWidth;
const HEIGHT = innerHeight;
// Fonts only some computers have, and one that all have for each.
const STAND_INS = [
  [/^(-apple-system|blinkmacsystemfont|system-ui|ui-sans-serif|ui-rounded|sans-serif|\.?sf .*|\.applesystem.*|helvetica( neue)?|segoe ui|roboto)$/i, "Arial"],
  [/^(ui-serif|serif|new york.*|times)$/i, "Times New Roman"],
  [/^(ui-monospace|monospace|sf ?mono.*|menlo|monaco|consolas)$/i, "Courier New"],
];
const pen = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
const pixels = (value) => parseFloat(value) || 0;
const round = (n) => Math.round(n * 100) / 100;

const colors = new Map();
const colorOf = (css) => {
  if (!colors.has(css)) {
    pen.clearRect(0, 0, 1, 1);
    pen.fillStyle = "#000";
    pen.fillStyle = css;
    pen.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = pen.getImageData(0, 0, 1, 1).data;
    const hex = [r, g, b].map((part) => part.toString(16).padStart(2, "0")).join("");
    colors.set(css, { hex, alpha: a / 255 });
  }
  return colors.get(css);
};

// ---- Fonts ----

const widthIn = (family, text, css = "100px") => {
  pen.font = `${css} ${family}`;
  return pen.measureText(text).width;
};
const quoted = (name) => `"${name.replaceAll('"', "")}"`;
const GENERIC = /^(-apple-system|blinkmacsystemfont|system-ui|ui-.*|serif|sans-serif|monospace|cursive|fantasy|math|emoji)$/i;
const isHere = (name) => GENERIC.test(name) || ["serif", "monospace"].some((other) =>
  widthIn(`${quoted(name)}, ${other}`, "mmmwwwiiil10") !== widthIn(other, "mmmwwwiiil10"));
const families = new Map();
// The font a list of names comes to here, and the one PowerPoint is told.
const familyOf = (list) => {
  if (!families.has(list)) {
    const names = list.split(",").map((name) => name.trim().replace(/^["']|["']$/g, ""));
    const here = names.find(isHere) || "serif";
    const named = STAND_INS.find(([known]) => known.test(here))?.[1] || here;
    families.set(list, { here: GENERIC.test(here) ? here : quoted(here), named });
  }
  return families.get(list);
};
const shapes = new Map();
// How far the letters of a font of 1 px reach above and below their line, and how high its line is.
const shapeOf = (family) => {
  if (!shapes.has(family)) {
    pen.font = `100px ${family}`;
    const { fontBoundingBoxAscent: up, fontBoundingBoxDescent: down } = pen.measureText("x");
    const probe = document.createElement("div");
    probe.style.cssText = "all:initial;position:absolute;visibility:hidden;white-space:pre;" +
      `line-height:normal;font:100px ${family}`;
    probe.textContent = "x";
    document.documentElement.append(probe);
    shapes.set(family, { up: up / 100, line: Math.max(probe.offsetHeight, up + down) / 100 });
    probe.remove();
  }
  return shapes.get(family);
};

// ---- What to leave in the picture ----

const parentOf = (node) => node.assignedSlot || node.parentElement || node.getRootNode().host || null;
const holds = (outer, inner) => {
  for (let one = inner; one; one = parentOf(one)) if (one === outer) return true;
  return false;
};
// How much of what an element draws is seen, or 0 when it is not drawn straight.
const seenOf = (element) => {
  let seen = 1;
  for (let one = element; one; one = parentOf(one)) {
    const style = getComputedStyle(one);
    if (style.rotate !== "none" && pixels(style.rotate.split(" ").pop()) !== 0) return 0;
    if (style.transform !== "none") {
      const { b, c, is2D } = new DOMMatrixReadOnly(style.transform);
      if (!is2D || Math.abs(b) > 0.001 || Math.abs(c) > 0.001) return 0;
    }
    if (style.mixBlendMode !== "normal" || (style.filter !== "none" && !/^drop-shadow/.test(style.filter))) return 0;
    seen *= Number(style.opacity);
  }
  return seen;
};
const isPlain = (style) => style.visibility === "visible" && style.writingMode === "horizontal-tb" &&
  (style.webkitBackgroundClip || style.backgroundClip) !== "text" &&
  !(pixels(style.webkitTextStrokeWidth) > 0);

// ---- Hiding ----

const hidden = globalThis.Highlight && CSS.highlights ? new Highlight() : null;
const HIDE = "color:transparent;-webkit-text-fill-color:transparent;text-shadow:none";
const sheets = new Set();
// WebKit highlights no text that has no element of its own: among the items of a flex box, beside
// blocks, or right in a component.
const loose = (element) => {
  if (/flex|grid|table(?!-c)|contents/.test(getComputedStyle(element).display)) return true;
  return [...element.children].some((child) => {
    const { display, position, float } = getComputedStyle(child);
    return !/^(inline|none|contents)/.test(display) && !/absolute|fixed/.test(position) && float === "none";
  });
};
const hide = (node) => {
  const element = parentOf(node);
  if (element instanceof SVGElement) {
    element.style.setProperty("transition", "none", "important");
    element.style.setProperty("fill", "transparent", "important");
    return;
  }
  if (hidden && node.parentElement && !loose(element)) {
    const root = node.getRootNode();
    if (!sheets.has(root)) {
      sheets.add(root);
      const sheet = document.createElement("style");
      sheet.textContent = `::highlight(rush-words){${HIDE}}`;
      (root === document ? document.documentElement : root).append(sheet);
    }
    const range = document.createRange();
    range.selectNodeContents(node);
    hidden.add(range);
  } else {
    // The page's own rules say nothing of it.
    const box = document.createElement("rush-words");
    box.style.cssText = `all:unset;${HIDE}`;
    node.replaceWith(box);
    box.append(node);
  }
  for (let one = element; one && one !== document.documentElement; one = parentOf(one)) {
    const style = getComputedStyle(one);
    if (style.textDecorationLine !== "none") {
      one.style.setProperty("text-decoration-color", "transparent", "important");
    }
    if (!/^(inline|contents)/.test(style.display)) break;
  }
};

// ---- Reading ----

const found = [];

// What the element's own style adds to a piece of its text.
const lookOf = (element, scale, seen) => {
  const style = getComputedStyle(element);
  const { here, named } = familyOf(style.fontFamily);
  const drawn = element instanceof SVGElement;
  const color = colorOf(drawn ? style.fill : style.webkitTextFillColor || style.color);
  const look = {
    size: pixels(style.fontSize) * scale,
    font: named,
    color: color.hex,
    bold: Number(style.fontWeight) >= 600,
    italic: style.fontStyle !== "normal",
    spacing: pixels(style.letterSpacing) * scale,
  };
  const alpha = color.alpha * seen;
  if (alpha < 0.995) look.alpha = round(alpha);
  if (["super", "sub"].includes(style.verticalAlign)) {
    look.raised = style.verticalAlign === "super";
    look.size *= 1.5;
  }
  for (let one = element; one; one = parentOf(one)) {
    const style = getComputedStyle(one);
    if (style.textDecorationLine.includes("underline")) look.underline = true;
    if (style.textDecorationLine.includes("line-through")) look.strike = true;
    if (one.localName === "a" && /^(https?|mailto):/i.test(one.getAttribute("href") || "")) look.link = one.href;
    if (!/^(inline|contents)/.test(style.display)) break;
  }
  return { look, here, style };
};

// The runs of a stretch of text as a reader sees them: its white space drawn together as the
// page does.
const runsOf = (pieces, scale, seen) => {
  const runs = [];
  let open = false;
  let gap = 0;
  for (const piece of pieces) {
    if (piece.gap) {
      // Room beside a word, as inside the ground of a piece of code, goes to the space there.
      const last = runs[runs.length - 1];
      if (last?.text.endsWith(" ")) {
        last.text = last.text.slice(0, -1);
        runs.push({ ...last, text: " ", spacing: round(last.spacing + piece.gap * scale) });
      } else {
        gap = piece.gap * scale;
      }
      continue;
    }
    if (piece.br) {
      if (runs.length) runs[runs.length - 1].text = runs[runs.length - 1].text.replace(/ $/, "");
      runs.push({ br: true, text: "" });
      open = false;
      continue;
    }
    const { look, here, style } = lookOf(parentOf(piece.node), scale, seen);
    let text = piece.node.data;
    if (!style.whiteSpace.startsWith("pre") && style.whiteSpace !== "break-spaces") {
      text = text.replace(/[ \t\r\n\f]+/g, " ");
      if (!open) text = text.replace(/^ /, "");
    } else if (style.whiteSpace === "pre-line") {
      text = text.replace(/[ \t]*\n[ \t]*/g, "\n").replace(/[ \t]+/g, " ");
    }
    if (!text) continue;
    if (style.textTransform === "uppercase") text = text.toLocaleUpperCase();
    if (style.textTransform === "lowercase") text = text.toLocaleLowerCase();
    if (style.textTransform === "capitalize") text = text.replace(/(^|\s)(\S)/g, (_, gap, c) => gap + c.toLocaleUpperCase());
    open = !/\s$/.test(text);
    // A font put in for another keeps the width of the words, so that their lines stay the same.
    if (quoted(look.font) !== here) {
      const css = `${look.italic ? "italic " : ""}${style.fontWeight} 100px`;
      const by = (widthIn(here, text, css) - widthIn(quoted(look.font), text, css)) / [...text].length;
      look.spacing += Math.max(-6, Math.min(6, by)) / 100 * look.size;
    }
    look.size = round(look.size);
    look.spacing = round(look.spacing);
    text.split("\n").forEach((line, at) => {
      if (at) runs.push({ br: true, text: "" });
      if (gap && line.startsWith(" ")) {
        runs.push({ text: " ", ...look, spacing: round(look.spacing + gap), here });
        line = line.slice(1);
      }
      gap = 0;
      if (line) runs.push({ text: line, ...look, here });
    });
  }
  const last = runs.findLast((run) => !run.br);
  if (last) last.text = last.text.trimEnd();
  while (runs.length && (runs[runs.length - 1].br || !runs[runs.length - 1].text)) runs.pop();
  return runs.filter((run) => run.br || run.text);
};

const linesOf = (rects) => {
  const lines = [];
  for (const { left, right, top, bottom } of rects) {
    const line = lines[lines.length - 1];
    const shared = line ? Math.min(line.bottom, bottom) - Math.max(line.top, top) : 0;
    if (line && shared > Math.min(line.bottom - line.top, bottom - top) / 2) {
      line.left = Math.min(line.left, left);
      line.right = Math.max(line.right, right);
      line.top = Math.min(line.top, top);
      line.bottom = Math.max(line.bottom, bottom);
      if (bottom - top > line.tall) Object.assign(line, { tall: bottom - top, main: top });
    } else {
      // `main` is where its largest letters start: a raised one starts above them.
      lines.push({ left, right, top, bottom, main: top, tall: bottom - top });
    }
  }
  return lines;
};

// How much wider the lines may become before one takes in the first word of the next.
const slackOf = (pieces, lines, size) => {
  let slack = Infinity;
  let at = 0;
  let broken = false;
  const range = document.createRange();
  for (const { node, br } of pieces) {
    if (br) broken = true;
    if (!node) continue;
    const keeps = getComputedStyle(parentOf(node)).whiteSpace.startsWith("pre");
    for (const word of node.data.matchAll(/\S+|\n/g)) {
      if (word[0] === "\n") {
        broken ||= keeps;
        continue;
      }
      range.setStart(node, word.index);
      range.setEnd(node, word.index + word[0].length);
      const rect = range.getClientRects()[0];
      if (!rect) continue;
      const line = lines.findIndex((l) => rect.top < l.bottom - 1 && rect.bottom > l.top + 1 && l.bottom - rect.bottom < l.bottom - l.top);
      if (line > at && !broken) {
        const room = lines[line - 1];
        slack = Math.min(slack, room.right - room.left + size / 4 + rect.width);
      }
      if (line > at) at = line;
      broken = false;
    }
  }
  return slack;
};

const BULLETS = { disc: "•", circle: "◦", square: "▪" };
const COUNTED = { decimal: "arabicPeriod", "lower-alpha": "alphaLcPeriod", "lower-latin": "alphaLcPeriod",
  "upper-alpha": "alphaUcPeriod", "upper-latin": "alphaUcPeriod", "lower-roman": "romanLcPeriod", "upper-roman": "romanUcPeriod" };
// The mark of a list's item, when PowerPoint has the same.
const markOf = (item) => {
  const style = getComputedStyle(item);
  if (style.display !== "list-item" || style.listStylePosition !== "outside" || style.listStyleImage !== "none") return null;
  const marker = getComputedStyle(item, "::marker");
  if (marker.content && !["normal", "none"].includes(marker.content)) return null;
  const mark = { color: colorOf(marker.color || style.color).hex };
  if (BULLETS[style.listStyleType]) return { ...mark, sign: BULLETS[style.listStyleType] };
  const count = COUNTED[style.listStyleType];
  if (!count) return null;
  let number = item.parentElement?.start ?? 1;
  for (const one of item.parentElement?.children || []) {
    if (one.localName !== "li") continue;
    if (one.hasAttribute("value")) number = one.value;
    if (one === item) return { ...mark, count, number };
    number++;
  }
  return null;
};

// Takes a stretch of text out of the picture, if it can be text in PowerPoint. `broken` says that
// something else stands in its lines.
const take = (element, pieces, broken, first) => {
  const nodes = pieces.filter((piece) => piece.node && piece.node.data.trim());
  const seen = nodes.length ? seenOf(element) : 0;
  if (seen < 0.02 || !nodes.every(({ node }) => isPlain(getComputedStyle(parentOf(node))))) return;
  const range = document.createRange();
  const rects = nodes.flatMap(({ node }) => {
    range.setStart(node, node.data.search(/\S/));
    range.setEnd(node, node.data.trimEnd().length);
    return [...range.getClientRects()].filter((rect) => rect.width > 0 && rect.height > 0);
  });
  const lines = linesOf(rects);
  if (!lines.length || (broken && lines.length > 1)) return;
  const left = Math.min(...lines.map((line) => line.left));
  const right = Math.max(...lines.map((line) => line.right));
  if (left < -2 || right > WIDTH + 2) return;
  if (lines[0].top < -2 || lines[lines.length - 1].bottom > HEIGHT + 2) return;
  const root = element.getRootNode();
  const over = root.elementFromPoint((lines[0].left + lines[0].right) / 2, (lines[0].top + lines[0].bottom) / 2);
  if (over && !holds(element, over) && !holds(over, element)) return;

  const box = element.getBoundingClientRect();
  // A width is known here only in whole pixels, so less than one says nothing.
  const wide = element.offsetWidth;
  const scale = !wide ? element.getScreenCTM?.()?.a || 1 : Math.abs(box.width - wide) < 1 ? 1 : box.width / wide;
  const runs = runsOf(pieces, scale, seen);
  if (!runs.length) return;
  const style = getComputedStyle(element);
  const inner = {
    left: box.left + (pixels(style.paddingLeft) + pixels(style.borderLeftWidth)) * scale,
    right: box.right - (pixels(style.paddingRight) + pixels(style.borderRightWidth)) * scale,
  };
  const ltr = style.direction === "ltr";
  let align = { start: ltr ? "left" : "right", end: ltr ? "right" : "left", "-webkit-center": "center",
    "-webkit-right": "right", "-webkit-left": "left" }[style.textAlign] || style.textAlign;
  if (element instanceof SVGElement) align = { middle: "center", end: "right" }[style.textAnchor] || "left";
  const flexes = /flex|grid/.test(style.display);
  if (flexes) {
    // The text is an item without an element of its own: where it lies says how it is aligned.
    const [before, after] = [left - inner.left, inner.right - right];
    if (before > 2) align = Math.abs(before - after) < 3 ? "center" : after < 2 ? "right" : "left";
  }
  const largest = runs.reduce((a, b) => ((b.size || 0) > (a.size || 0) ? b : a));
  const [was, is] = [shapeOf(largest.here), shapeOf(quoted(largest.font))];
  const natural = is.line * largest.size;
  const several = lines.length > 1;
  const lastLine = lines[lines.length - 1];
  const pitch = several ? (lastLine.main - lines[0].main) / (lines.length - 1)
    : pixels(style.lineHeight) * scale || natural;
  // The letters stand where they stood, whatever font they are in.
  const base = lines[0].main + was.up * largest.size;
  const mark = first ? markOf(element) : null;
  const [from, to] = (several || mark) && !flexes && !(element instanceof SVGElement)
    ? [inner.left, inner.right] : [left, right];
  found.push({
    element, mark, several, align, from, to,
    needs: right - left,
    slack: several ? slackOf(pieces, lines, largest.size) : Infinity,
    // Where the text of a list's item starts after its mark.
    hang: !mark ? 0 : mark.sign ? 0.85 * largest.size
      : widthIn(largest.here, `${mark.number}. `) / 100 * largest.size,
    y: base - is.up * largest.size,
    end: lastLine.main,
    top: lines[0].main,
    size: largest.size, natural, pitch,
    heading: /^h[1-6]$/.test(element.localName) ? Number(element.localName[1]) : 0,
    runs,
  });
  nodes.forEach(({ node }) => hide(node));
  if (mark) element.style.setProperty("list-style-type", "none", "important");
};

const LEFT_OUT = new Set(["canvas", "video", "audio", "img", "picture", "iframe", "object", "embed", "script",
  "style", "template", "noscript", "head", "textarea", "input", "select", "meter", "progress", "math"]);
const childrenOf = (element) => {
  if (element.shadowRoot) return element.shadowRoot.childNodes;
  const given = element.localName === "slot" ? element.assignedNodes() : [];
  return given.length ? given : element.childNodes;
};
const readDrawing = (svg) => {
  for (const text of svg.querySelectorAll("text")) {
    // Each placed part is a line of its own.
    const spans = [...text.querySelectorAll("tspan")].filter((span) => ["x", "y", "dy"].some((a) => span.hasAttribute(a)));
    for (const one of spans.length ? spans : [text]) {
      const nodes = [];
      const walker = document.createTreeWalker(one, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) nodes.push({ node: walker.currentNode });
      take(one, nodes, true, false);
    }
  }
};
const read = (element) => {
  if (getComputedStyle(element).display === "none" || LEFT_OUT.has(element.localName)) return;
  if (element instanceof SVGElement) return readDrawing(element);
  let pieces = [];
  let after = false;
  let first = true;
  const flush = (broken) => {
    if (pieces.some((piece) => piece.node?.data.trim())) {
      take(element, pieces, broken || after, first);
      first = false;
    }
    pieces = [];
    after = broken;
  };
  const visit = (node) => {
    if (node.nodeType === Node.TEXT_NODE) return void pieces.push({ node });
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    if (node.localName === "br") return void pieces.push({ br: true });
    const { display, position, float } = getComputedStyle(node);
    if (display === "none") return;
    const flows = position !== "absolute" && position !== "fixed" && float === "none";
    const inline = display === "inline" || display === "contents";
    if (inline && !LEFT_OUT.has(node.localName) && !(node instanceof SVGElement)) {
      const beside = (side) => {
        const style = getComputedStyle(node);
        const gap = display === "contents" ? 0 : ["padding-", "margin-", "border-"].reduce((sum, part) =>
          sum + pixels(style.getPropertyValue(part + side + (part === "border-" ? "-width" : ""))), 0);
        if (gap) pieces.push({ gap });
      };
      beside("left");
      childrenOf(node).forEach(visit);
      return beside("right");
    }
    if (flows) flush(display.startsWith("inline"));
    read(node);
  };
  childrenOf(element).forEach(visit);
  flush(false);
};

read(document.body);
if (hidden) CSS.highlights.set("rush-words", hidden);

// ---- Boxes ----

const sameLook = (a, b) => a.element.parentElement === b.element.parentElement && a.mark && b.mark &&
  !!a.mark.sign === !!b.mark.sign && a.align === b.align && Math.abs(a.from - b.from) < 1 &&
  Math.abs(a.size - b.size) < 0.5 && b.top > a.end;
const boxes = [];
for (const one of found) {
  const box = boxes[boxes.length - 1];
  const paragraph = { runs: one.runs.map(({ here, ...run }) => run), mark: one.mark || undefined };
  if (box && sameLook(box.last, one)) {
    // The items of a list are one text.
    const pitch = Math.max(...[box.last, one].filter((o) => o.several).map((o) => o.pitch), 0);
    if (pitch) box.pitch = pitch;
    paragraph.before = round(Math.max(0, one.top - box.last.end - (box.pitch || one.pitch)));
    box.needs = Math.max(box.needs, one.needs);
    box.slack = Math.min(box.slack, one.slack);
    box.hang = Math.max(box.hang, one.hang);
    box.paragraphs.push(paragraph);
    box.last = one;
    continue;
  }
  boxes.push({ ...one, last: one, paragraphs: [paragraph] });
}
const title = boxes.filter((box) => box.heading).sort((a, b) => a.heading - b.heading)[0];
return JSON.stringify(boxes.map((box) => {
  const { natural, pitch, align, from, to, needs, slack, hang } = box;
  const wraps = box.several || !!box.mark;
  // Letters come out a little wider or narrower in another program. The lines end at the same
  // words when the text has half the room that would let them take in another.
  let w = needs;
  if (wraps && align === "justify") w = to - from + 1;
  else if (slack < Infinity) w = Math.min(needs + 1.5 * box.size, Math.max(needs + 1, (needs + slack) / 2));
  else if (wraps) w = Math.max(to - from, needs * 1.03);
  const x = align === "center" ? (from + to - w) / 2 : align === "right" ? to - w : from;
  // The room between lines lies above each, the first too.
  const line = wraps && (box.several || box.paragraphs.length > 1) ? pitch / natural : 1;
  const y = box.y - (line - 1) * natural;
  return {
    x: round(x - hang), y: round(y), w: round(w + hang),
    h: round(box.end - box.top + natural),
    hang: round(hang), wraps, align, line: round(line), title: box === title || undefined,
    paragraphs: box.paragraphs,
  };
}));
