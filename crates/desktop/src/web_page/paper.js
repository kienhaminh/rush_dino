// Says where to cut a document into pages (`models/export/paper.rs`), so that no line, picture or
// row of a table is cut through. Runs as the body of an async function in the app's own world and
// answers JSON: how far down each page starts, and how high it is.
const HEIGHT = "%HEIGHT%";
const solid = [];
const add = (top, bottom) => {
  if (bottom > top && bottom - top <= HEIGHT) solid.push([top + scrollY, bottom + scrollY]);
};
// What a document calls a note, a warning or the like is written as its first words.
for (const quote of document.querySelectorAll("blockquote")) {
  const text = quote.querySelector("p")?.firstChild;
  const mark = text?.nodeType === Node.TEXT_NODE && /^\s*\[!(note|tip|important|warning|caution)\]\s*/i.exec(text.data);
  if (!mark) continue;
  text.data = text.data.slice(mark[0].length);
  const name = document.createElement("strong");
  name.textContent = mark[1][0].toUpperCase() + mark[1].slice(1).toLowerCase();
  quote.prepend(name);
}
for (const more of document.querySelectorAll("details")) more.open = true;
for (const picture of [...document.images]) {
  if (!picture.naturalWidth) picture.replaceWith(picture.alt);
}
const range = document.createRange();
const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
while (walker.nextNode()) {
  range.selectNodeContents(walker.currentNode);
  // Letters may take more room than their line has. Lines that overlapped would never be cut.
  const line = parseFloat(getComputedStyle(walker.currentNode.parentElement).lineHeight);
  for (const { top, bottom } of range.getClientRects()) {
    const over = Math.max(0, bottom - top - line) / 2 || 0;
    add(top + over, bottom - over);
  }
}
for (const element of document.querySelectorAll("img, tr, hr, input")) {
  const { top, bottom } = element.getBoundingClientRect();
  add(top, bottom);
}
// A short piece of code stays whole, and a long one starts with its first line.
for (const code of document.querySelectorAll("pre")) {
  const { top, bottom } = code.getBoundingClientRect();
  add(top, bottom - top < HEIGHT / 3 ? bottom : top + 24);
}
// A heading stays with what it is over.
for (const heading of document.querySelectorAll("h1, h2, h3, h4, h5, h6")) {
  const next = heading.nextElementSibling?.getBoundingClientRect();
  if (next) add(heading.getBoundingClientRect().top, Math.min(next.bottom, next.top + 36));
}
solid.sort((a, b) => a[0] - b[0]);
const end = Math.ceil(document.body.getBoundingClientRect().bottom + scrollY);
const pages = [];
let top = 0;
while (top < end || !pages.length) {
  let cut = Math.min(top + HEIGHT, end);
  if (cut < end) {
    // Each move up may bring the cut into another line, in the next cell or the heading before.
    for (let at = solid.length - 1; at >= 0; at--) {
      const [from, to] = solid[at];
      if (from < cut - 1 && to > cut + 1 && from > top) {
        cut = from;
        at = solid.length;
      }
    }
  }
  pages.push([top, Math.max(1, cut - top)]);
  // The room between two blocks is not carried over to the next page.
  const next = solid.find(([from]) => from >= cut - 1);
  top = next && next[0] < end ? Math.max(cut, Math.floor(next[0]) - 8) : Math.max(cut, end);
}
return JSON.stringify(pages);
