// Runs beside every frame of a canvas, in a world the frame cannot see. It finds, measures and
// changes elements when the board asks, over a port only the board holds.
(() => {
  if (window === top || parent !== top) return;
  const NODE = "data-rd";
  const SIMPLE = {
    rect: ["x", "y"], image: ["x", "y"], use: ["x", "y"], foreignObject: ["x", "y"], text: ["x", "y"],
    circle: ["cx", "cy"], ellipse: ["cx", "cy"], line: ["x1", "y1", "x2", "y2"],
  };
  // What a drawing says in attributes where a page says it in its style.
  const PAINT = new Set(["fill", "stroke", "stroke-width", "opacity", "font-size", "font-weight"]);
  const STYLE = [
    "display", "position", "flex-direction", "justify-content", "align-items", "row-gap",
    "column-gap", "padding-top", "padding-right", "padding-bottom", "padding-left",
    "background-color", "background-image", "color", "font-size", "font-weight", "line-height",
    "text-align", "border-top-left-radius", "border-top-right-radius", "opacity", "fill", "stroke",
    "stroke-width",
  ];
  const { port1: port, port2 } = new MessageChannel();
  parent.postMessage({ rush: "%KEY%" }, "*", [port2]);
  const say = (said, data) => port.postMessage({ said, ...data });

  const round = (n) => Math.round(n * 10) / 10;
  const nodeOf = (el) => Number(el.getAttribute(NODE));
  const allOf = (node) => [...document.querySelectorAll(`[${NODE}="${node}"]`)];
  // A shared script makes one element of its file many times over, all with one name. The one
  // the board last heard of is meant, or the `nth` when the frame has loaded since.
  let last = null;
  const byNode = (node, nth) => {
    if (nth === undefined && last && last.isConnected && nodeOf(last) === node) return last;
    const all = allOf(node);
    return all[nth || 0] || all[0] || null;
  };
  const isSvg = (el) => el instanceof SVGElement && !(el instanceof SVGSVGElement && !el.ownerSVGElement);
  const isWhole = (el) => el === document.body || el === document.documentElement ||
    (el instanceof SVGSVGElement && el.parentElement === document.body && nodeOf(el) === 0);
  const boxOf = (el) => {
    const r = el.getBoundingClientRect();
    return [r.x, r.y, r.width, r.height];
  };
  const fileOf = (url) => url.host === location.host ? decodeURIComponent(url.pathname.slice(1)) : null;
  let styled = Promise.resolve();
  const squash = (text) => text.split("\n").map((line) => line.replace(/[ \t\r\f]+/g, " ").trim())
    .join("\n");
  const keepsLines = (el) => getComputedStyle(el).whiteSpace.startsWith("pre");

  // The element's whole text, if it holds only text and line breaks.
  const textOf = (el) => {
    let text = "";
    for (const child of el.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) text += child.data.replace(/\s*\n\s*/g, " ");
      else if (child.localName === "br") text += "\n";
      else return null;
    }
    return ["input", "textarea", "select", "img", "video", "canvas", "br", "hr"].includes(el.localName)
      ? null : squash(text).trim();
  };
  const runs = (el) => {
    // Comments and elements lie between two stretches of text, as they do in the file.
    const found = [];
    let run = [];
    for (const child of [...el.childNodes, null]) {
      if (child && child.nodeType === Node.TEXT_NODE) {
        run.push(child);
        continue;
      }
      if (run.some((text) => text.data.trim())) found.push(run);
      run = [];
    }
    return found;
  };

  // Where the element can go: `free` moves it by the pointer, `flow` changes its place in line.
  const wayOf = (el) => {
    if (isWhole(el)) return null;
    if (isSvg(el)) return "free";
    const { position, display } = getComputedStyle(el);
    if (position === "absolute" || position === "fixed") return "free";
    const peers = [...el.parentElement.children].filter((peer) => peer.hasAttribute(NODE));
    return peers.length > 1 && !display.startsWith("table") && display !== "inline" ? "flow" : null;
  };
  const sizable = (el) => {
    if (isWhole(el)) return false;
    if (isSvg(el)) return ["rect", "image", "foreignObject", "ellipse", "circle"].includes(el.localName);
    return !["inline", "contents"].includes(getComputedStyle(el).display) &&
      !getComputedStyle(el).display.startsWith("table-");
  };

  // ---- Names: which shared value a color of the element is, from the declaration that wins ----
  const weight = (selector) => {
    const plain = selector.replace(/"[^"]*"|'[^']*'/g, "");
    const count = (pattern) => (plain.match(pattern) || []).length;
    return [count(/#[\w-]+/g), count(/\.[\w-]+|\[|:(?!:|not\(|is\(|where\()[\w-]+/g), count(/(^|[\s>+~(,])[a-z][\w-]*/gi)];
  };
  const heavier = (a, b) => (a[0] - b[0] || a[1] - b[1] || a[2] - b[2]) >= 0;
  const rulesFor = (el, list, found) => {
    for (const rule of list) {
      if (rule instanceof CSSStyleRule) {
        const matching = rule.selectorText.split(/,(?![^(]*\))/).filter((one) => {
          try { return el.matches(one); } catch { return false; }
        });
        for (const one of matching) found.push([weight(one), rule.style]);
      } else if (rule instanceof CSSImportRule) {
        if (rule.styleSheet) rulesFor(el, rule.styleSheet.cssRules, found);
      } else if (rule instanceof CSSMediaRule ? matchMedia(rule.conditionText).matches : rule.cssRules) {
        rulesFor(el, rule.cssRules, found);
      }
    }
    return found;
  };
  const declared = (el, names) => {
    const said = (style) => names.map((name) => style.getPropertyValue(name)).find(Boolean);
    const own = said(el.style);
    if (own) return own;
    let best = null;
    const sheets = [...document.styleSheets].filter((sheet) => !sheet.disabled);
    for (const sheet of sheets) {
      for (const [heavy, style] of rulesFor(el, sheet.cssRules, [])) {
        const value = said(style);
        if (value && (!best || heavier(heavy, best.heavy))) best = { heavy, value };
      }
    }
    return best ? best.value : names.map((name) => el.getAttribute(name)).find(Boolean) || null;
  };
  const COLORS = { "background-color": ["background-color", "background"], color: ["color"], fill: ["fill"], stroke: ["stroke"] };
  const namesOf = (el) => {
    const found = {};
    for (const [property, names] of Object.entries(COLORS)) {
      let at = el, value = declared(el, names);
      // The color of text comes from what it is in, until something says otherwise.
      while (property !== "background-color" && !value && (at = at.parentElement)) value = declared(at, names);
      const name = /^\s*var\(\s*--([\w-]+)\s*(,[^()]*)?\)\s*$/.exec(value || "");
      if (name) found[property] = name[1];
    }
    return found;
  };
  // The component a shared script drew the element in.
  const partOf = (el) => {
    for (let at = el.parentElement; at; at = at.parentElement) if (at.localName.includes("-")) return at.localName;
    return null;
  };
  const about = (el) => {
    last = el;
    const computed = getComputedStyle(el);
    const style = {};
    for (const name of STYLE) style[name] = computed.getPropertyValue(name);
    const chain = [];
    for (let at = el; at && !isWhole(at); at = at.parentElement) {
      if (at.hasAttribute(NODE)) chain.push(nodeOf(at));
    }
    return {
      node: nodeOf(el), chain, tag: el.localName, box: boxOf(el), text: textOf(el), svg: isSvg(el),
      way: wayOf(el), sizable: sizable(el), style, names: namesOf(el), classes: [...el.classList],
      nth: allOf(nodeOf(el)).indexOf(el), part: partOf(el),
    };
  };

  // ---- Changes. Each is made in the running frame and told in the words of the file. ----
  let changes = [];
  const note = (el, kind, name, value) => {
    const node = nodeOf(el);
    let change = changes.find((one) => one.node === node);
    if (!change) changes.push(change = { node, style: {}, attrs: {} });
    if (name) change[kind][name] = value;
  };
  const style = (el, name, value) => {
    if (value === null) el.style.removeProperty(name);
    else el.style.setProperty(name, value);
    note(el, "style", name, value);
  };
  const attr = (el, name, value) => {
    if (value === null) el.removeAttribute(name);
    else el.setAttribute(name, value);
    note(el, "attrs", name, value);
  };
  const paint = (el, name, value) => {
    if (!isSvg(el) || !PAINT.has(name)) return style(el, name, value);
    const own = el.style.getPropertyValue(name);
    const probe = document.createElementNS(el.namespaceURI, el.localName);
    probe.style.setProperty(name, value);
    el.setAttribute(name, value);
    el.after(probe);
    const taken = !own && getComputedStyle(el).getPropertyValue(name) ===
      getComputedStyle(probe).getPropertyValue(name);
    probe.remove();
    note(el, "attrs", name, value);
    if (!taken) style(el, name, value);
  };
  const number = (el, name) => {
    const written = el.getAttribute(name);
    if (written === null) return 0;
    return /^\s*-?[\d.]+(px)?\s*$/.test(written) ? parseFloat(written) : NaN;
  };
  // A distance in the frame, in the units `el` (or what holds it) is drawn in.
  const local = (el, dx, dy) => {
    const m = el.getScreenCTM && el.getScreenCTM();
    if (!m) return [dx, dy];
    const det = m.a * m.d - m.b * m.c;
    return det ? [(m.d * dx - m.c * dy) / det, (m.a * dy - m.b * dx) / det] : [dx, dy];
  };
  const start = (el) => {
    const computed = getComputedStyle(el);
    const names = SIMPLE[el.localName];
    const simple = isSvg(el) && names && !el.hasAttribute("transform") &&
      computed.transform === "none" && names.every((name) => !Number.isNaN(number(el, name))) &&
      !el.querySelector("[x],[y],[dx],[dy]");
    return {
      el, simple, names,
      at: simple ? names.map((name) => number(el, name)) : [parseFloat(computed.left) || 0, parseFloat(computed.top) || 0],
      transform: el.getAttribute("transform"), box: boxOf(el),
      attrs: [...el.attributes].map(({ name, value }) => [name, value]),
    };
  };
  const move = (from, dx, dy) => {
    const { el } = from;
    if (!isSvg(el)) {
      const width = el.offsetWidth;
      style(el, "left", `${round(from.at[0] + dx)}px`);
      style(el, "top", `${round(from.at[1] + dy)}px`);
      // Held at its right edge too, it would grow instead of moving.
      if (el.offsetWidth !== width) style(el, "right", "auto");
      return;
    }
    if (from.simple) {
      const by = local(el, dx, dy);
      from.names.forEach((name, i) => attr(el, name, String(round(from.at[i] + by[i % 2]))));
      return;
    }
    const by = local(el.parentElement, dx, dy).map(round);
    attr(el, "transform", `translate(${by[0]} ${by[1]})${from.transform ? " " + from.transform : ""}`);
  };
  const size = (from, width, height) => {
    const { el } = from;
    if (isSvg(el)) {
      const [w, h] = local(el, width, height).map((side) => round(Math.max(1, Math.abs(side))));
      const box = el.getBBox();
      if (el.localName === "ellipse" || el.localName === "circle") {
        const r = [round(w / 2), round(h / 2)];
        if (el.localName === "circle") r[0] = r[1] = Math.max(...r);
        attr(el, "cx", String(round(box.x + r[0])));
        attr(el, "cy", String(round(box.y + r[1])));
        if (el.localName === "circle") attr(el, "r", String(r[0]));
        else { attr(el, "rx", String(r[0])); attr(el, "ry", String(r[1])); }
        return;
      }
      attr(el, "width", String(w));
      attr(el, "height", String(h));
      return;
    }
    const computed = getComputedStyle(el);
    const extra = (sides) => computed.boxSizing === "border-box" ? 0
      : sides.reduce((sum, side) => sum + parseFloat(computed[side]), 0);
    if (width !== from.box[2]) {
      const inside = extra(["paddingLeft", "paddingRight", "borderLeftWidth", "borderRightWidth"]);
      style(el, "width", `${round(Math.max(1, width - inside))}px`);
    }
    if (height !== from.box[3]) {
      const inside = extra(["paddingTop", "paddingBottom", "borderTopWidth", "borderBottomWidth"]);
      style(el, "height", `${round(Math.max(1, height - inside))}px`);
    }
  };
  const retype = (el, now) => {
    const was = textOf(el);
    if (was === null || was === now) return;
    const lines = isSvg(el) ? [now.replaceAll("\n", " ")] : now.split("\n");
    el.replaceChildren(...lines.flatMap((line, i) => i ? [document.createElement("br"), line] : [line]));
    note(el, "style");
    changes.find((one) => one.node === nodeOf(el)).text = { was, now, pre: false };
  };
  const done = () => {
    const made = changes;
    changes = [];
    return made;
  };

  // ---- Dragging ----
  let held = null;
  const placeInLine = (el, x, y) => {
    const peers = [...el.parentElement.children].filter((peer) =>
      peer !== el && peer.hasAttribute(NODE) && getComputedStyle(peer).display !== "none" &&
      !["absolute", "fixed"].includes(getComputedStyle(peer).position));
    let best = null;
    for (const peer of peers) {
      const r = peer.getBoundingClientRect();
      const far = Math.hypot(Math.max(r.left - x, 0, x - r.right), Math.max(r.top - y, 0, y - r.bottom));
      if (!best || far < best.far) best = { peer, r, far };
    }
    if (!best) return null;
    const { peer, r } = best;
    const mine = el.getBoundingClientRect();
    const parentStyle = getComputedStyle(el.parentElement);
    const column = parentStyle.display.includes("flex") ? parentStyle.flexDirection.startsWith("column")
      : Math.min(mine.bottom, r.bottom) - Math.max(mine.top, r.top) <= 0;
    const after = column ? y > r.top + r.height / 2 : x > r.left + r.width / 2;
    const line = column ? [r.left, after ? r.bottom : r.top, r.width, 0]
      : [after ? r.right : r.left, r.top, 0, r.height];
    return { peer, after, line };
  };

  // ---- Writing in place ----
  let writing = null;
  const written = (root) => {
    let text = "";
    const read = (node) => {
      for (const child of node.childNodes) {
        if (child.nodeType === Node.TEXT_NODE) text += child.data;
        else if (child.localName === "br") text += "\n";
        else {
          if (text && !text.endsWith("\n") && child.localName === "div") text += "\n";
          read(child);
        }
      }
    };
    read(root);
    return text;
  };
  const stopWriting = (keep) => {
    if (!writing) return;
    const { el, host, run, was, pre, before, undo, ends } = writing;
    writing = null;
    getSelection().removeAllRanges();
    const now = pre ? written(host) : squash(written(host).replace(/\u200b/g, ""));
    undo();
    const changed = keep && now !== was;
    if (changed) {
      const text = pre ? [now] : now.replace(/^\n+|\n+$/g, "").split("\n");
      const nodes = text.flatMap((line, i) => i ? [document.createElement("br"), line] : [line]);
      if (run === null) el.replaceChildren(...(isSvg(el) ? [text.join(" ")] : nodes));
      else {
        const [first, ...rest] = runs(el)[run];
        rest.forEach((node) => node.remove());
        first.replaceWith(ends[0], ...nodes, ends[1]);
      }
    } else before.forEach((data, node) => { node.data = data; });
    say("written", {
      node: nodeOf(el), info: about(el),
      text: changed ? { run, was, now, pre } : null,
    });
  };
  const write = (el, x, y) => {
    let run = null;
    if (textOf(el) === null) {
      const at = document.caretRangeFromPoint && document.caretRangeFromPoint(x, y);
      run = at ? runs(el).findIndex((texts) => texts.includes(at.startContainer)) : -1;
      if (run < 0) return false;
    } else if (el.textContent.trim() === "" && !isSvg(el) && el.childElementCount) return false;
    const pre = !isSvg(el) && keepsLines(el);
    const before = new Map();
    // The spaces around a stretch, which part it from what is beside it.
    let host, undo, ends = null;
    if (isSvg(el)) {
      if (el.localName !== "text" && el.localName !== "tspan") return false;
      // SVG text takes no caret, so a box with the same look is written in instead.
      const computed = getComputedStyle(el), [left, top, width] = boxOf(el);
      const scale = Math.hypot(el.getScreenCTM().a, el.getScreenCTM().b);
      host = document.createElement("div");
      host.style.cssText = `position:absolute;left:${left}px;top:${top}px;min-width:${width}px;` +
        `white-space:pre;outline:none;margin:0;line-height:1.15;font:${computed.font};` +
        `font-size:${parseFloat(computed.fontSize) * scale}px;line-height:1.15;` +
        `letter-spacing:${computed.letterSpacing};color:${computed.fill}`;
      host.textContent = el.textContent.trim();
      document.body.append(host);
      const shown = el.style.visibility;
      el.style.visibility = "hidden";
      undo = () => { host.remove(); el.style.visibility = shown; };
    } else if (run === null) {
      host = el;
      el.childNodes.forEach((node) => { if (node.data !== undefined) before.set(node, node.data); });
      undo = () => { el.removeAttribute("contenteditable"); el.style.outline = ""; };
    } else {
      const texts = runs(el)[run], all = texts.map((text) => text.data).join("");
      ends = [/^\s*/.exec(all)[0], /\s*$/.exec(all)[0]];
      host = document.createElement("span");
      host.style.cssText = "all:unset;display:inline";
      texts[0].before(host);
      host.append(...texts);
      undo = () => host.replaceWith(...host.childNodes);
    }
    const was = pre ? written(host) : squash(written(host).replace(/\s*\n\s*/g, (gap, at) =>
      host.querySelector("br") ? gap : " "));
    if (!pre) {
      // The lines of the file are not lines of the text.
      for (const node of host.childNodes) {
        if (node.nodeType === Node.TEXT_NODE) node.data = node.data.replace(/\s*\n\s*/g, " ");
      }
    }
    writing = { el, host, run, was, pre, before, undo, ends };
    host.setAttribute("contenteditable", "plaintext-only");
    host.style.outline = "none";
    host.focus({ preventScroll: true });
    getSelection().selectAllChildren(host);
    return true;
  };
  const measure = () => writing && say("writing", {
    box: boxOf(writing.host.isConnected ? writing.host : writing.el),
  });

  const act = {
    pick({ x, y }) {
      const hit = document.elementFromPoint(x, y);
      const el = hit && hit.closest(`[${NODE}]`);
      return el && !isWhole(el) ? about(el) : null;
    },
    outline({ x, y }) {
      const hit = document.elementFromPoint(x, y);
      const el = hit && hit.closest(`[${NODE}]`);
      return el && !isWhole(el) ? { node: nodeOf(el), box: boxOf(el) } : null;
    },
    about({ node, nth }) {
      const el = byNode(node, nth);
      return el && !isWhole(el) ? about(el) : null;
    },
    boxes({ nodes }) {
      return nodes.map((node) => { const el = byNode(node); return el ? boxOf(el) : null; });
    },
    // Loads a stylesheet that changed. The old one stays until the new one is there, so nothing
    // flashes.
    restyle({ file, n }) {
      const again = async () => {
        const links = [...document.querySelectorAll("link[rel~=stylesheet]")]
          .filter((link) => fileOf(new URL(link.href, location.href)) === file);
        await Promise.all(links.map((link) => new Promise((loaded) => {
          const next = link.cloneNode();
          const url = new URL(link.href, location.href);
          url.searchParams.set("again", n);
          next.href = url.href;
          next.onload = next.onerror = () => { link.remove(); loaded(); };
          link.after(next);
        })));
      };
      return styled = styled.then(again, again);
    },
    // Gives the element another of the design's text styles, or none, and takes out what it says
    // of its own that the style says.
    wear({ node, style: name, among, clear }) {
      const el = byNode(node);
      if (!el || isWhole(el)) return null;
      const drop = among.filter((one) => one !== name && el.classList.contains(one));
      el.classList.remove(...drop);
      if (name) el.classList.add(name);
      if (!el.classList.length) el.removeAttribute("class");
      note(el, "style");
      changes.find((one) => one.node === nodeOf(el)).classes = { add: name, drop };
      for (const property of clear) {
        if (el.style.getPropertyValue(property)) style(el, property, null);
      }
      return { changes: done(), refused: [], info: about(el) };
    },
    // Sets named fields: a style, or the element's place, size or text.
    set({ node, fields }) {
      const el = byNode(node);
      if (!el || isWhole(el)) return null;
      const refused = [];
      const from = start(el);
      for (const [name, value] of Object.entries(fields)) {
        if (name === "x") move(from, value - from.box[0], 0);
        else if (name === "y") move(start(el), 0, value - from.box[1]);
        else if (name === "width") size(from, value, from.box[3]);
        else if (name === "height") size(from, from.box[2], value);
        else if (name === "text") retype(el, value);
        else if (value !== null && !CSS.supports(name, value)) refused.push(name);
        else paint(el, name, value);
      }
      return { changes: done(), refused, info: about(el) };
    },
    grab({ node, x, y }) {
      const el = byNode(node);
      const way = el && wayOf(el);
      if (!el) return null;
      held = { ...start(el), way, spot: [x, y] };
      return { way, box: held.box, sizable: sizable(el) };
    },
    drag({ dx, dy, x, y }) {
      if (!held) return null;
      if (held.way === "free") {
        move(held, dx, dy);
        return { box: boxOf(held.el) };
      }
      held.place = placeInLine(held.el, x, y);
      return { line: held.place && held.place.line };
    },
    stretch({ width, height, dx, dy }) {
      if (!held) return null;
      size(held, width, height);
      if (held.way === "free" && (dx || dy)) move(held, dx, dy);
      return { box: boxOf(held.el) };
    },
    drop({ keep }) {
      if (!held) return null;
      const { el, place, attrs } = held;
      const made = done();
      held = null;
      if (!keep) {
        for (const { name } of [...el.attributes]) el.removeAttribute(name);
        for (const [name, value] of attrs) el.setAttribute(name, value);
        return { changes: [], info: about(el) };
      }
      if (place) {
        place.peer[place.after ? "after" : "before"](el);
        return {
          changes: [], info: about(el),
          order: { node: nodeOf(el), beside: nodeOf(place.peer), after: place.after },
        };
      }
      return { changes: made, info: about(el) };
    },
    write({ node, x, y }) {
      const el = byNode(node);
      if (!el || isWhole(el) || !write(el, x, y)) return false;
      measure();
      return true;
    },
    stop({ keep }) {
      stopWriting(keep);
      return true;
    },
    here: () => true,
    parent({ node }) {
      const el = byNode(node);
      const up = el && el.parentElement && el.parentElement.closest(`[${NODE}]`);
      return up && !isWhole(up) ? about(up) : null;
    },
  };
  port.onmessage = ({ data: { id, ask, args } }) => {
    let reply = null;
    try {
      reply = act[ask](args || {});
    } catch (error) {
      console.error(error);
    }
    if (reply instanceof Promise) reply.then(() => port.postMessage({ id, reply: true }));
    else port.postMessage({ id, reply });
  };

  addEventListener("input", () => measure(), true);
  addEventListener("pointerdown", (event) => {
    if (writing && !writing.host.contains(event.target)) stopWriting(true);
  }, true);
  addEventListener("blur", () => stopWriting(true));
  addEventListener("keydown", (event) => {
    const meta = event.metaKey || event.ctrlKey;
    if (writing) {
      event.stopImmediatePropagation();
      if (event.key === "Escape" || (event.key === "Enter" && (meta || isSvg(writing.el)))) {
        event.preventDefault();
        stopWriting(true);
      }
      return;
    }
    if (event.key === "Escape") say("escape");
  }, true);
  // In a show the slide is turned by keys and clicks it has no use for itself.
  const USES = "a, button, input, textarea, select, option, label, summary, video, audio, iframe, " +
    "[contenteditable], [tabindex], [onclick], [role=button]";
  const isUsed = (event) => event.defaultPrevented || !event.isTrusted;
  addEventListener("keydown", (event) => {
    const on = event.target instanceof Element && event.target.closest(USES);
    if (writing || isUsed(event) || (on && event.key !== "Escape")) return;
    say("key", { key: event.key, shift: event.shiftKey, meta: event.metaKey || event.ctrlKey || event.altKey });
  });
  addEventListener("click", (event) => {
    if (!isUsed(event) && event.target instanceof Element && !event.target.closest(USES)) say("click");
  });
  // Zooming is the board's, also over a frame someone uses.
  addEventListener("wheel", (event) => {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    say("wheel", {
      x: event.clientX, y: event.clientY, dy: event.deltaY, mode: event.deltaMode, pinch: event.ctrlKey,
    });
  }, { passive: false, capture: true });
  addEventListener("click", (event) => {
    const link = event.target instanceof Element && event.target.closest("a[href]");
    if (!link || !event.isTrusted || event.defaultPrevented) return;
    const url = new URL(link.href, location.href);
    if (url.host === location.host && url.pathname === location.pathname && url.hash) return;
    event.preventDefault();
    const file = fileOf(url);
    say("link", file === null ? { url: url.href } : { file });
  });
  // The board needs the frame's elements, not its pictures.
  const ready = () => say("ready");
  if (document.readyState === "loading") addEventListener("DOMContentLoaded", ready, { once: true });
  else ready();
})();
