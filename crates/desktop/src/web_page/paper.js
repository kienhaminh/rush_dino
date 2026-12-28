// Lays a document out as sheets of paper (`models/export/paper.rs`), cut so that no line, picture
// or row of a table is cut through. Runs as the body of an async function in the app's own world
// and answers JSON: how high the text of each sheet is, and the pictures that could not be loaded.
// `turnTo(n)` then shows the nth sheet in place of the page, from 0.
const [WIDE, HIGH, MARGIN] = "%PAPER%";
const ROOM = HIGH - 2 * MARGIN;
// What lies outside the text's part of a sheet is not drawn, so nothing runs into the margins.
const text = document.createElement("paper-text");
const sheet = document.createElement("paper-sheet");
text.append(...document.body.childNodes);
sheet.append(text);
document.body.append(sheet);
sheet.style.cssText = `display:block;overflow:hidden;margin:${MARGIN}px;width:${WIDE - 2 * MARGIN}px`;
text.style.display = "block";

// What a document calls a note, a warning or the like is written as its first words.
for (const quote of text.querySelectorAll("blockquote")) {
  const first = quote.querySelector("p")?.firstChild;
  const mark = first?.nodeType === Node.TEXT_NODE && /^\s*\[!(note|tip|important|warning|caution)\]\s*/i.exec(first.data);
  if (!mark) continue;
  first.data = first.data.slice(mark[0].length);
  const name = document.createElement("strong");
  name.textContent = mark[1][0].toUpperCase() + mark[1].slice(1).toLowerCase();
  quote.prepend(name);
}
for (const more of text.querySelectorAll("details")) more.open = true;
const missing = [];
for (const picture of [...text.querySelectorAll("img")]) {
  // A drawing that names no size of its own may say 0 too.
  if (picture.naturalWidth || (await picture.decode().then(() => true, () => false))) continue;
  missing.push(picture.getAttribute("src") ?? "");
  picture.replaceWith(picture.alt);
}
// A table too wide for the sheet is drawn smaller. Its lines do not get thinner, so it may take
// more than once.
for (const table of text.querySelectorAll("table")) {
  const room = table.parentElement.clientWidth;
  for (let zoom = 1, turn = 0; turn < 4; turn++) {
    const wide = table.getBoundingClientRect().width;
    if (wide <= room) break;
    zoom *= (room / wide) * 0.995;
    table.style.zoom = zoom;
  }
}

const start = text.getBoundingClientRect().top;
const solid = [];
// Where the screen's pixels are, a picture ends and the next one starts at the same place.
const even = (y) => Math.round((y - start) * devicePixelRatio) / devicePixelRatio;
const add = (top, bottom) => {
  if (bottom > top && bottom - top <= ROOM) solid.push([even(top), even(bottom)]);
};
const range = document.createRange();
const walker = document.createTreeWalker(text, NodeFilter.SHOW_TEXT);
while (walker.nextNode()) {
  range.selectNodeContents(walker.currentNode);
  // Letters may take more room than their line has. Lines that overlapped would never be cut.
  const line = parseFloat(getComputedStyle(walker.currentNode.parentElement).lineHeight);
  for (const { top, bottom } of range.getClientRects()) {
    const over = Math.max(0, bottom - top - line) / 2 || 0;
    add(top + over, bottom - over);
  }
}
for (const element of text.querySelectorAll("img, tr, hr, input")) {
  const { top, bottom } = element.getBoundingClientRect();
  add(top, bottom);
}
// A short piece of code stays whole, and a long one starts with its first line.
for (const code of text.querySelectorAll("pre")) {
  const { top, bottom } = code.getBoundingClientRect();
  add(top, bottom - top < ROOM / 3 ? bottom : top + 24);
}
// A heading stays with what it is over.
for (const heading of text.querySelectorAll("h1, h2, h3, h4, h5, h6")) {
  const next = heading.nextElementSibling?.getBoundingClientRect();
  if (next) add(heading.getBoundingClientRect().top, Math.min(next.bottom, next.top + 36));
}
solid.sort((a, b) => a[0] - b[0]);
const end = Math.ceil(text.getBoundingClientRect().bottom - start);
const cuts = [];
let top = 0;
while (top < end || !cuts.length) {
  let cut = Math.min(top + ROOM, end);
  if (cut < end) {
    // Each move up may bring the cut into another line, in the next cell or the heading before.
    for (let at = solid.length - 1; at >= 0; at--) {
      const [from, to] = solid[at];
      if (from < cut && to > cut && from > top) {
        cut = from;
        at = solid.length;
      }
    }
  }
  const next = solid.find(([from]) => from >= cut);
  // WebKit can include the next line in the PDF's searchable text when it touches
  // the print rect. Inset that edge only if the last point is entirely blank.
  const inset = next?.[0] === cut && !solid.some(([from, to]) => from < cut && to > cut - 1);
  cuts.push([top, Math.max(1, cut - top - (inset ? 1 : 0))]);
  // The room between two blocks is not carried over to the next page.
  top = next && next[0] < end ? Math.max(cut, Math.floor(next[0]) - 8) : Math.max(cut, end);
}
globalThis.turnTo = (n) => {
  const [top, high] = cuts[n];
  text.style.marginTop = `${-top}px`;
  sheet.style.height = `${high}px`;
  scrollTo(0, 0);
};
return JSON.stringify({ sheets: cuts.map(([, high]) => high), missing });
