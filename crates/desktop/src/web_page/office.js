// Runs beside an Office file that macOS turned into a page, in the app's own script world; the
// file's own page runs no script. It lays the pages out on the app's ground and mends what the
// converter leaves out, going by the note the app puts in the page (models/media/office.rs).
"use strict";
(() => {
  const EDGE = 32;
  // What the tools floating at the bottom cover.
  const DOCK = 72;
  // The converter counts in points and the screen in pixels, 72 and 96 to the inch.
  const OWN_SIZE = 96 / 72;
  const LINE = "0 0 0 1px rgb(0 0 0 / .06), 0 2px 10px rgb(0 0 0 / .12)";
  // Fonts of Office that a Mac may not have, and what stands in for them. Calibri runs narrow:
  // at full size its stand-in would push words out of their boxes.
  const FACES = [["", "400", "normal"], ["-Bold", "700", "normal"], ["-Italic", "400", "italic"],
    ["-BoldItalic", "700", "italic"]].map(([cut, weight, slant]) =>
    `@font-face { font-family: "Rush Narrow"; src: local("HelveticaNeue${cut}"), ` +
    `local("Arial${cut.replace("-", " ").replace("BoldI", "Bold I")}"); font-weight: ${weight}; ` +
    `font-style: ${slant}; size-adjust: 90%; }`).join("\n");
  const standIn = (family) => {
    if (/calibri|carlito/i.test(family)) return '"Rush Narrow", "Helvetica Neue", Arial, sans-serif';
    if (/consolas|courier|mono|menlo/i.test(family)) return "Menlo, monospace";
    if (/times|cambria|georgia|garamond|palatino|antiqua|constantia|bookman|roman|(^|[^s]) ?serif/i
      .test(family)) return '"Times New Roman", serif';
    return '"Helvetica Neue", Arial, sans-serif';
  };
  const whole = (family) => {
    // Apple's own Times sets the marks of "ế" beside the letter. This one runs just as wide.
    const marked = /^\s*["']?times["']?\s*(,|$)/i.test(family) ? '"Times New Roman", ' : "";
    return `${marked}${family}, ${standIn(family)}`;
  };
  const GONE = `.rush-gone { display: inline-flex; align-items: center; justify-content: center;
    box-sizing: border-box; overflow: hidden; border: 1px solid #ddd !important; background: #f7f7f7;
    color: #6b6b6b; font: 9px "Helvetica Neue", Arial, sans-serif; }`;
  const LOOKS = {
    letter: `
      .rush-paper { margin: 0 auto ${EDGE}px !important; background: #fff; box-shadow: ${LINE}; }
      .rush-typed { box-sizing: border-box; width: 612px; min-height: 792px; padding: 72px; }
      .rush-paper:not(.rush-typed) td { padding: 0 5px; }
      table.rush-lined td { border: thin solid #7f7f7f; }
      ${GONE}`,
    deck: `
      .rush-paper { margin: 0 auto 20px !important; box-shadow: ${LINE} !important; }
      ${GONE}`,
    workbook: `
      .rush-paper { position: relative; width: max-content; background: #fff; box-shadow: ${LINE}; }
      img:not([src]) { display: none; }`,
  };
  const app = window.webkit.messageHandlers.rushPage;
  const say = (what) => app.postMessage("board\n" + JSON.stringify(what));
  const root = () => document.documentElement;

  /// Every rule names a font that is there. A letter such as "ế" gets none at all from the
  /// converter in a presentation: it takes the font of the letters beside it.
  const mendFonts = () => {
    const fonts = new Map();
    const without = new Set();
    for (const sheet of document.styleSheets) {
      let rules;
      try { rules = sheet.cssRules; } catch { continue; }
      for (const rule of rules) {
        const family = rule.style && rule.style.fontFamily;
        if (!family) continue;
        const name = (/^\.([\w-]+)/.exec(rule.selectorText) || [])[1];
        if (/^(""|'')$/.test(family.trim())) {
          rule.style.removeProperty("font-family");
          if (name) without.add(name);
          continue;
        }
        rule.style.fontFamily = whole(family);
        if (name) fonts.set(name, rule.style.fontFamily);
      }
    }
    const fontOf = (el) => el && fonts.get(el.classList[0]);
    for (const name of without) {
      for (const el of document.getElementsByClassName(name)) {
        let [before, after] = [el.previousElementSibling, el.nextElementSibling];
        while (before && !fontOf(before)) before = before.previousElementSibling;
        while (after && !fontOf(after)) after = after.nextElementSibling;
        const font = fontOf(before) || fontOf(after);
        if (font) el.style.fontFamily = font;
      }
    }
  };

  /// Gives a letter's lists the marks and indents the file has. The converter leaves out many
  /// marks, sets every level at one indent, and starts the first line right after its mark.
  const mendLists = (items = []) => {
    const lines = [...document.querySelectorAll("div[class] div[class]")]
      .filter((line) => !line.querySelector("p, div, table"));
    const markOf = (line) => {
      const [first, next] = line.children;
      const text = next ? first.textContent.trim() : "";
      return /^([^\p{L}\p{N}\s]|o|[\p{L}\p{N}.]{1,8}[.)])$/u.test(text) ? first : null;
    };
    lines.forEach((line, i) => {
      let mark = markOf(line);
      const item = items.length === lines.length ? items[i] : null;
      // A number the app counts another way stays as the converter wrote it.
      const same = !mark || !/[\p{L}\p{N}]/u.test(mark.textContent) || mark.textContent.trim() === item?.mark;
      if (item && same) {
        line.style.marginLeft = `${item.left}px`;
        line.style.textIndent = `${item.first}px`;
        if (item.close) line.style.marginBottom = "0";
        if (mark) mark.remove();
        mark = null;
        if (item.mark && line.firstElementChild) {
          mark = document.createElement("span");
          mark.className = line.firstElementChild.className;
          mark.textContent = `${item.mark} `;
          line.prepend(mark);
        }
      }
      const room = -parseFloat(getComputedStyle(line).textIndent);
      if (mark && room > 0) {
        mark.style.cssText += `; display: inline-block; white-space: pre; text-indent: 0; min-width: ${room}px`;
      }
    });
  };

  let kind = "letter";
  let papers = [];
  let own = { width: 1, height: 1 };
  let zoom = 1;
  /// Where the middle of the window is in the file, from 0 to 1, down and across.
  let middle = 0;
  let across = 0;
  const seen = () => {
    const { scrollWidth, scrollHeight, clientWidth } = root();
    middle = (scrollY + innerHeight / 2) / Math.max(1, scrollHeight);
    // A sheet read from its first column stays there.
    across = kind === "workbook" && scrollX <= 0 ? 0 : (scrollX + clientWidth / 2) / Math.max(1, scrollWidth);
  };

  const scale = () => {
    // Without the scroll bar, which some have always in view.
    const wide = (root().clientWidth - 2 * EDGE) / own.width;
    if (kind === "workbook") return OWN_SIZE;
    if (kind === "letter") return Math.min(OWN_SIZE, wide);
    return Math.min(wide, (innerHeight - EDGE - DOCK) / own.height);
  };
  /// Fits the pages to the window, times the user's zoom, with the same place in the middle.
  const lay = () => {
    const [down, along] = [middle, across];
    const fit = () => {
      const now = Math.max(.1, scale() * zoom);
      for (const paper of papers) paper.style.zoom = now;
    };
    const room = root().clientWidth;
    fit();
    // The pages may have brought the scroll bar, or sent it away.
    if (root().clientWidth !== room) fit();
    scrollTo(along * root().scrollWidth - root().clientWidth / 2,
      scrollY > 0 ? down * root().scrollHeight - innerHeight / 2 : 0);
    seen();
  };

  let page = 0;
  const watch = () => {
    if (kind !== "deck") return;
    const read = new IntersectionObserver((changes) => {
      for (const change of changes) {
        if (!change.isIntersecting) continue;
        page = papers.indexOf(change.target);
        say({ said: "at", page, pages: papers.length });
      }
    }, { rootMargin: "-50% 0px -50% 0px" });
    papers.forEach((paper) => read.observe(paper));
    say({ said: "at", page, pages: papers.length });
  };

  globalThis.office = {
    go(to) {
      const next = Math.min(papers.length - 1, Math.max(0, to));
      if (!papers[next]) return;
      papers[next].scrollIntoView();
      // At once: the next key may come before the slide is seen.
      page = next;
    },
    zoom(to) { zoom = to; lay(); },
    ground(color) { root().style.background = color; },
    move(key) {
      const by = { up: -60, down: 60, pageup: -innerHeight * .9, pagedown: innerHeight * .9,
        home: -Infinity, end: Infinity }[key];
      if (key === "left" || key === "right") {
        if (kind === "deck") this.go(page + (key === "left" ? -1 : 1));
        else scrollBy(key === "left" ? -60 : 60, 0);
      } else if (Number.isFinite(by)) scrollBy(0, by);
      else scrollTo(scrollX, by < 0 ? 0 : root().scrollHeight);
    },
  };

  addEventListener("DOMContentLoaded", () => {
    let note = {};
    try { note = JSON.parse(document.querySelector("meta[name=rushdino]").content); } catch { /* none */ }
    kind = note.kind in LOOKS ? note.kind : "letter";
    zoom = note.zoom || 1;
    const body = document.body;
    mendFonts();
    const style = document.createElement("style");
    const font = note.font ? whole(`"${note.font.replaceAll(/["\\]/g, "")}"`) : standIn("");
    const size = note.size ? `font-size: ${Number(note.size)}px;` : "";
    style.textContent = `${FACES}
      html { visibility: visible !important; scroll-padding: ${EDGE}px 0 ${DOCK}px; }
      body { box-sizing: border-box; width: max-content; min-width: 100%; margin: 0 !important;
        padding: ${EDGE}px ${EDGE}px ${DOCK}px; background: none !important; font-family: ${font};
        ${size} cursor: auto; }
      table { ${size} }
      ${LOOKS[kind]}`;
    document.head.append(style);
    papers = [...body.querySelectorAll(kind === "deck" ? ":scope > div.slide" : ":scope > div")];
    if (kind === "letter" && !(papers.length === 1 && papers[0].classList.length)) {
      // The converter of plain and open documents writes straight into the body.
      const paper = document.createElement("div");
      paper.className = "rush-typed";
      paper.append(...body.childNodes);
      body.append(paper);
      papers = [paper];
    }
    papers.forEach((paper) => paper.classList.add("rush-paper"));
    const tables = document.getElementsByTagName("table");
    if (note.tables && note.tables.length === tables.length) {
      note.tables.forEach(({ lined, after }, i) => {
        if (lined) tables[i].classList.add("rush-lined");
        if (after === undefined || !note.after) return;
        // Only what has the document's room under it takes the table's.
        for (const line of tables[i].querySelectorAll("p, td > div > div")) {
          const has = parseFloat(getComputedStyle(line).marginBottom);
          if (Math.abs(has - note.after) < .3) line.style.marginBottom = `${after}px`;
        }
      });
    }
    if (kind === "letter") {
      mendLists(note.items);
      // A column is as wide as the file says, not as its words are. The converter only says "at most".
      for (const cell of body.querySelectorAll("td > div")) {
        const most = parseFloat(cell.style.maxWidth);
        if (most > 10) cell.style.width = cell.style.maxWidth = `${most - 10}px`;
      }
    }
    if (kind !== "workbook") {
      // A picture on the web, or one of a kind the converter doesn't know.
      for (const picture of body.querySelectorAll("img:not([src])")) {
        const gone = document.createElement("span");
        gone.style.cssText = picture.style.cssText;
        const { width, height } = picture.getBoundingClientRect();
        gone.style.width = `${width}px`;
        gone.style.height = `${height}px`;
        gone.className = `${picture.className} rush-gone`;
        if (width > 90 && height > 20) gone.textContent = "Picture not shown";
        picture.replaceWith(gone);
      }
    }
    if (papers[0]) own = { width: papers[0].offsetWidth || 1, height: papers[0].offsetHeight || 1 };
    lay();
    watch();
    addEventListener("scroll", seen, { passive: true });
    addEventListener("resize", lay);
  });
  addEventListener("keydown", (event) => {
    const by = { "=": 1, "+": 1, "-": -1, 0: 0 }[event.key];
    if (event.metaKey && by !== undefined) {
      event.preventDefault();
      say({ said: "zoom", by });
    } else if (kind === "deck" && !event.metaKey && /^Arrow(Left|Right)$/.test(event.key)) {
      event.preventDefault();
      globalThis.office.move(event.key === "ArrowLeft" ? "left" : "right");
    }
  }, true);
})();
