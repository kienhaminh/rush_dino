// The canvas board: frames that run side by side, and everything the pointer does to them. It
// lives in the app's own world of the board's page. What it changes it tells the app, which
// writes the files; what the app or a bot changed comes back through `board.sync`.
//
// The board of a deck is a stage: it holds one slide, and what is picked is always on it. In the
// show the slide is all there is.
(() => {
  if (window !== top) return;
  const KEY = "%KEY%";
  const app = window.webkit.messageHandlers.rushPage;
  const say = (said, data) => app.postMessage("board\n" + JSON.stringify({ said, ...data }));
  const NEAREST = 0.02, FARTHEST = 16;
  const SNAP = 6, SLOP = 3;
  // Room the board leaves around what it shows, for the dock and the labels.
  const PADS = {
    board: { left: 48, right: 48, top: 56, bottom: 96 },
    stage: { left: 32, right: 32, top: 28, bottom: 76 },
    show: { left: 0, right: 0, top: 0, bottom: 0 },
  };
  let PAD = PADS.board;
  // Zoomed out over more frames than this, the board shows their pictures.
  const MOST_LIVE = 12, PICTURE_ZOOM = 0.35;
  const STEPS = [0.1, 0.25, 0.4, 0.5, 0.75, 1, 1.5, 2, 4, 8];

  const frames = new Map();
  const view = { x: 0, y: 0, z: 0.4 };
  let picked = [];
  let element = null; // { path, info }
  let hover = null, drag = null, guides = [], line = null, sweep = null;
  let using = false, writing = null, space = false, shown = false;
  // The slide before stays in sight until the one that takes its place has loaded.
  let stage = false, presenting = false, fitted = false, leaving = null;
  let world, glass, over, dots;

  const clamp = (n, low, high) => Math.min(high, Math.max(low, n));
  const round = (n) => Math.round(n * 10) / 10;
  const rectOf = (f) => ({ x: f.x, y: f.y, w: f.w, h: f.h });
  const around = (rects) => {
    if (!rects.length) return null;
    const x = Math.min(...rects.map((r) => r.x)), y = Math.min(...rects.map((r) => r.y));
    return {
      x, y, w: Math.max(...rects.map((r) => r.x + r.w)) - x, h: Math.max(...rects.map((r) => r.y + r.h)) - y,
    };
  };
  // With the next picture, or soon where none are drawn: behind other windows, or off the screen.
  const soon = (then) => {
    let done = false;
    const once = () => { if (!done) { done = true; then(); } };
    requestAnimationFrame(once);
    setTimeout(once, 120);
  };
  const toWorld = (x, y) => [(x - view.x) / view.z, (y - view.y) / view.z];

  // ---- Talking to a frame ----
  const ask = (frame, what, args) => new Promise((answer) => {
    if (!frame || !frame.port) return answer(null);
    const id = ++frame.asked;
    frame.waiting.set(id, { what, args, answer });
    frame.port.postMessage({ id, ask: what, args });
  });
  const heard = (frame, data) => {
    if (data.id) {
      const asked = frame.waiting.get(data.id);
      frame.waiting.delete(data.id);
      if (asked) asked.answer(data.reply);
      return;
    }
    if (data.said === "ready") return ran(frame);
    if (presenting) {
      if (data.said === "key") turn(data);
      else if (data.said === "click") say("command", { name: "next" });
      else if (data.said === "link") say(...(data.url ? ["link", { url: data.url }] : ["open", { path: data.file }]));
      return;
    }
    if (data.said === "writing") {
      if (writing && writing.path === frame.path) { writing.box = data.box; draw(); }
    } else if (data.said === "written") {
      if (data.text) edited(frame, { changes: [{ node: data.node, style: {}, attrs: {}, text: data.text }] });
      if (writing && writing.path === frame.path) {
        writing = null;
        letUse();
        glass.focus({ preventScroll: true });
        if (element && element.path === frame.path) hold(frame, data.info);
        swap(frame);
      }
    } else if (data.said === "escape") say("command", { name: "stop-using" });
    else if (data.said === "wheel") {
      const [x, y] = [view.x + (frame.x + data.x) * view.z, view.y + (frame.y + data.y) * view.z];
      zoomBy(data, x, y);
    } else if (data.said === "link") {
      if (data.url) return say("link", { url: data.url });
      const to = frames.get(data.file);
      if (to) { choose([to.path]); show([to]); } else say("open", { path: data.file });
    }
  };
  addEventListener("message", (event) => {
    if (!event.data || event.data.rush !== KEY || !event.ports[0]) return;
    for (const frame of frames.values()) {
      const which = frame.next && frame.next.contentWindow === event.source ? "next"
        : frame.el && frame.el.contentWindow === event.source ? "el" : null;
      if (!which) continue;
      if (which === "next") frame.nextPort = event.ports[0];
      else frame.port = event.ports[0];
      event.ports[0].onmessage = ({ data }) => heard(frame, data);
      return;
    }
  });

  // ---- Running frames, one at a time: one that never ends is then known by name ----
  let loading = null;
  const load = () => {
    if (loading) return;
    const wanting = [...frames.values()].filter((f) => f.stale && !f.note && f.runs);
    const frame = wanting.find((f) => picked.includes(f.path)) || wanting[0];
    if (!frame) {
      if (!shown) { shown = true; say("shown"); }
      return;
    }
    frame.stale = false;
    // One that never took its place makes way for the newer one.
    if (frame.next) frame.next.remove();
    frame.nextPort = null;
    frame.arrived = false;
    loading = frame;
    say("loading", { path: frame.path });
    const el = document.createElement("iframe");
    el.src = frame.url;
    el.style.visibility = "hidden";
    frame.next = el;
    frame.coming = frame.rev;
    frame.box.append(el);
    frame.timer = setTimeout(() => ran(frame), 4000);
  };
  const ran = (frame) => {
    if (loading !== frame) return;
    clearTimeout(frame.timer);
    loading = null;
    say("loaded", { path: frame.path });
    frame.arrived = true;
    swap(frame);
    load();
  };
  // Asks that change nothing, so the frame that loaded meanwhile answers them as well.
  const LOOKS = ["pick", "outline", "about", "boxes", "parent"];
  // The new frame takes the place of the old one, once nobody writes or drags in that.
  const swap = (frame) => {
    if (!frame.arrived || frame.dropping || (writing && writing.path === frame.path) ||
      (drag && drag.frame === frame)) return;
    const { next, el } = frame;
    // The old frame stays until the new one has drawn, so a reload never flashes.
    soon(() => {
      next.style.visibility = "";
      if (el) el.remove();
      leave();
      if (frame.el === next) again(frame).then(() => { if (frame.then) frame.then(); frame.then = null; });
    });
    Object.assign(frame, {
      el: next, next: null, port: frame.nextPort, nextPort: null, running: frame.coming, arrived: false,
    });
    const asked = [...frame.waiting.values()];
    frame.waiting.clear();
    for (const { what, args, answer } of asked) {
      if (LOOKS.includes(what)) ask(frame, what, args).then(answer);
      else answer(null);
    }
  };
  const leave = () => {
    if (leaving) leaving.remove();
    leaving = null;
  };
  // After a reload the picked element is looked up again by its place in the file.
  const again = async (frame) => {
    if (!element || element.path !== frame.path) return draw();
    const was = element, node = element.want ?? element.info?.node;
    const nth = element.info?.nth ?? 0;
    const info = node === undefined ? null : await ask(frame, "about", { node, nth });
    if (element === was) hold(frame, info);
  };

  // ---- The view ----
  let telling = false, asked = "";
  const settle = () => {
    const [across, down] = (stage && keepIn()) || [view.z, view.z];
    // One pixel of the screen, for what must stay a hairline however far away.
    world.style.setProperty("--px", `${1 / view.z}px`);
    world.style.transform = `translate(${view.x}px, ${view.y}px) scale(${across}, ${down})`;
    dots.style.backgroundPosition = `${view.x}px ${view.y}px`;
    draw();
    if (telling) return;
    telling = true;
    soon(() => {
      telling = false;
      say("view", { x: view.x, y: view.y, z: view.z });
      cull();
    });
  };
  // Only frames near the view run; far out over many, pictures the app draws stand in for them.
  const cull = () => {
    const pad = 300;
    const near = [...frames.values()].filter((f) => {
      const [left, top, w, h] = onScreen(f);
      return left < innerWidth + pad && top < innerHeight + pad && left + w > -pad && top + h > -pad;
    });
    const far = !using && !writing && view.z < PICTURE_ZOOM && near.length > MOST_LIVE;
    const wanted = [];
    for (const f of frames.values()) {
      const seen = near.includes(f);
      const undrawn = f.pictured === f.look && !f.picture;
      const still = far && !undrawn && !(element && element.path === f.path);
      f.runs = seen && !still;
      if (seen && still && !f.note && f.rev && f.pictured !== f.look) wanted.push(f);
      for (const el of [f.el, f.next]) {
        if (el) el.style.display = f.runs || (seen && still && !f.picture) ? "" : "none";
      }
      if (f.picture) f.picture.style.display = seen && still ? "" : "none";
    }
    const list = wanted.map((f) => `${f.path} ${f.look}`).join("\n");
    if (list && list !== asked) say("pictures", { paths: wanted.map((f) => f.path) });
    asked = list;
    load();
  };
  // A slide that fits stays in the middle, and one that does not covers the stage. Its edges lie
  // on whole pixels of the screen, or the paper behind it would show along them: answers the
  // scale across and down for that, less than a pixel off the view's.
  const keepIn = () => {
    const [slide] = frames.values();
    if (!slide) return null;
    const whole = (n) => Math.round(n * devicePixelRatio) / devicePixelRatio;
    const [, , w, h] = onScreen(slide);
    const held = (at, size, before, room) => size <= room ? before + (room - size) / 2
      : clamp(at, before + room - size, before);
    view.x = whole(held(view.x + slide.x * view.z, w, PAD.left, innerWidth - PAD.left - PAD.right)) - slide.x * view.z;
    view.y = whole(held(view.y + slide.y * view.z, h, PAD.top, innerHeight - PAD.top - PAD.bottom)) - slide.y * view.z;
    return [whole(w) / slide.w, whole(h) / slide.h];
  };
  const zoomTo = (z, x = innerWidth / 2, y = innerHeight / 2) => {
    fitted = false;
    z = clamp(z, NEAREST, FARTHEST);
    const [wx, wy] = toWorld(x, y);
    Object.assign(view, { x: x - wx * z, y: y - wy * z, z });
    settle();
  };
  const zoomBy = ({ dy, mode, pinch }, x, y) => {
    const step = (mode === 1 ? dy * 16 : dy) * (pinch ? 0.01 : 0.004);
    zoomTo(view.z * Math.exp(-clamp(step, -0.6, 0.6)), x, y);
  };
  const show = (list, closest = stage ? FARTHEST : 1) => {
    const all = around(list.map(rectOf));
    if (!all) return;
    fitted = true;
    const w = Math.max(80, innerWidth - PAD.left - PAD.right);
    const h = Math.max(80, innerHeight - PAD.top - PAD.bottom);
    const z = clamp(Math.min(w / all.w, h / all.h), NEAREST, closest);
    Object.assign(view, {
      x: PAD.left + (w - all.w * z) / 2 - all.x * z, y: PAD.top + (h - all.h * z) / 2 - all.y * z, z,
    });
    settle();
  };

  // Moves the view as little as it takes to show the frame, and no nearer.
  const reveal = (f) => {
    const [x, y, w, h] = onScreen(f);
    const right = innerWidth - PAD.right, bottom = innerHeight - PAD.bottom;
    if (w <= right - PAD.left && h <= bottom - PAD.top) {
      view.x += Math.max(PAD.left - x, 0) + Math.min(right - x - w, 0);
      view.y += Math.max(PAD.top - y, 0) + Math.min(bottom - y - h, 0);
      settle();
    } else if (x + w < 40 || y + h < 40 || x > innerWidth - 40 || y > innerHeight - 40) show([f]);
  };

  // ---- What is picked ----
  const tell = () => say("select", {
    frames: picked, path: element ? element.path : null, info: element ? element.info : null,
  });
  const choose = (paths) => {
    if (writing) stopWriting();
    if (stage) paths = [...frames.keys()];
    const same = !element && paths.length === picked.length && paths.every((p) => picked.includes(p));
    picked = paths;
    element = null;
    hover = null;
    draw();
    if (!same) tell();
  };
  const hold = (frame, info) => {
    picked = [frame.path];
    element = info ? { path: frame.path, info } : null;
    hover = null;
    draw();
    tell();
  };
  const edited = (frame, { changes, order }) => {
    if (changes.length || order) say("edit", { path: frame.path, rev: frame.running, changes, order: order || null });
  };

  // ---- Drawing over the frames ----
  const place = (kind, x, y, w, h, text) => {
    const el = document.createElement("div");
    el.className = kind;
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
    if (w !== null) el.style.width = `${w}px`;
    if (h !== null) el.style.height = `${h}px`;
    if (text !== undefined) el.textContent = text;
    over.append(el);
    return el;
  };
  const onScreen = ({ x, y, w, h }) => [view.x + x * view.z, view.y + y * view.z, w * view.z, h * view.z];
  const inFrame = (f, [x, y, w, h]) => onScreen({ x: f.x + x, y: f.y + y, w, h });
  const HANDLES = { nw: [0, 0], ne: [1, 0], sw: [0, 1], se: [1, 1] };
  const CURSORS = { nw: "nwse-resize", se: "nwse-resize", ne: "nesw-resize", sw: "nesw-resize", n: "ns-resize", s: "ns-resize", e: "ew-resize", w: "ew-resize" };
  const handles = ([x, y, w, h], sides) => {
    const edge = (dir, l, t, ew, eh) => {
      if (![...dir].every((side) => sides.includes(side))) return;
      const el = place("edge", l, t, ew, eh);
      el.dataset.dir = dir;
      el.style.cursor = CURSORS[dir];
    };
    edge("n", x, y - 4, w, 8);
    edge("s", x, y + h - 4, w, 8);
    edge("w", x - 4, y, 8, h);
    edge("e", x + w - 4, y, 8, h);
    if (w < 24 || h < 16) return;
    for (const [dir, [across, down]] of Object.entries(HANDLES)) {
      if (![...dir].every((side) => sides.includes(side))) continue;
      const el = place("handle", x + w * across, y + h * down, null, null);
      el.dataset.dir = dir;
      el.style.cursor = CURSORS[dir];
    }
  };
  const ring = (box, w, h) => {
    place("ring", box[0] - 1, box[1] - 1, box[2] + 2, box[3] + 2);
    place("size", box[0] + box[2] / 2, box[1] + box[3] + 8, null, null, `${Math.round(w)} × ${Math.round(h)}`);
  };
  const sidesOf = (info) => !info.sizable ? "" : info.way === "free" && !info.svg ? "nsew" : "se";
  const draw = () => {
    over.replaceChildren();
    for (const f of stage ? [] : frames.values()) {
      const [x, y, w] = onScreen(f);
      if (x > innerWidth || y > innerHeight + 20 || x + w < 0 || y + f.h * view.z < 0 || w < 24) continue;
      const label = place("label" + (picked.includes(f.path) ? " on" : ""), x, y - 19, null, null, f.name);
      label.style.maxWidth = `${w}px`;
      label.dataset.path = f.path;
    }
    if (hover && !drag && !writing) {
      const f = frames.get(hover.path);
      if (f) place("hover", ...(hover.box ? inFrame(f, hover.box) : onScreen(f)));
    }
    if (writing) {
      const f = frames.get(writing.path);
      if (f && writing.box) {
        const [x, y, w, h] = inFrame(f, writing.box);
        place("ring", x - 3, y - 3, w + 6, h + 6);
      }
    } else if (element && element.info) {
      const f = frames.get(element.path);
      if (f) {
        const box = inFrame(f, element.info.box);
        ring(box, element.info.box[2], element.info.box[3]);
        if (!using) handles(box, sidesOf(element.info));
      }
    } else if (picked.length && !stage) {
      const chosen = picked.map((path) => frames.get(path)).filter(Boolean);
      for (const f of chosen.length > 1 ? chosen : []) place("ring", ...onScreen(f)).style.borderWidth = "1px";
      const all = around(chosen.map(rectOf));
      if (all) {
        ring(onScreen(all), all.w, all.h);
        if (chosen.length === 1 && chosen[0].html && !using) handles(onScreen(all), "nsew");
      }
    }
    for (const g of guides) {
      const [x, y, w, h] = onScreen(g);
      place("guide", x, y, g.w ? w : 1, g.h ? h : 1);
    }
    if (line) {
      const f = frames.get(line.path);
      const [x, y, w, h] = inFrame(f, line.box);
      place("line", x - 1, y - 1, Math.max(3, w), Math.max(3, h));
    }
    if (sweep) place("sweep", sweep.x, sweep.y, sweep.w, sweep.h);
  };

  // ---- Snapping ----
  // The nearest shift that lines an edge or the middle of `rect` up with another frame.
  const snap = (rect, others, reach, sides) => {
    const spots = (r, across) => across ? [r.x, r.x + r.w / 2, r.x + r.w] : [r.y, r.y + r.h / 2, r.y + r.h];
    const found = [true, false].map((across) => {
      const mine = spots(rect, across);
      const use = !sides ? [0, 1, 2] : sides.includes(across ? "w" : "n") ? [0]
        : sides.includes(across ? "e" : "s") ? [2] : [];
      let best = null;
      for (const other of others) {
        for (const at of spots(other, across)) {
          for (const i of use) {
            const by = at - mine[i];
            if (Math.abs(by) <= reach && (!best || Math.abs(by) < Math.abs(best.by))) best = { by, at };
          }
        }
      }
      return best;
    });
    const by = [found[0] ? found[0].by : 0, found[1] ? found[1].by : 0];
    const moved = { ...rect };
    if (!sides) { moved.x += by[0]; moved.y += by[1]; }
    const lines = found.flatMap((best, i) => {
      if (!best) return [];
      const across = i === 0;
      const on = others.filter((o) => spots(o, across).some((at) => Math.abs(at - best.at) < 0.01));
      const all = around([moved, ...on]);
      return [across ? { x: best.at, y: all.y, w: 0, h: all.h } : { x: all.x, y: best.at, w: all.w, h: 0 }];
    });
    return { dx: by[0], dy: by[1], lines };
  };
  const isSeen = (f) => {
    const [x, y, w, h] = onScreen(f);
    return x < innerWidth && y < innerHeight && x + w > 0 && y + h > 0;
  };
  const rest = (moving) => [...frames.values()].filter((f) => !moving.includes(f) && isSeen(f)).map(rectOf);

  // ---- The pointer ----
  const frameAt = (px, py) => {
    const [x, y] = toWorld(px, py);
    return [...frames.values()].reverse().find((f) => x >= f.x && y >= f.y && x < f.x + f.w && y < f.y + f.h);
  };
  const within = (f, px, py) => {
    const [x, y] = toWorld(px, py);
    return { x: x - f.x, y: y - f.y };
  };
  const reposition = (f) => Object.assign(f.box.style, {
    left: `${f.x}px`, top: `${f.y}px`, width: `${f.w}px`, height: `${f.h}px`,
  });
  const grabFrames = (event, paths) => {
    const moving = paths.map((path) => frames.get(path));
    drag = {
      kind: "frames", moving, from: moving.map(rectOf), copy: event.altKey,
      move(dx, dy, now) {
        const by = [dx / view.z, dy / view.z];
        if (now.shiftKey) by[Math.abs(dx) > Math.abs(dy) ? 1 : 0] = 0;
        const all = around(this.from);
        const near = now.metaKey ? { dx: 0, dy: 0, lines: [] }
          : snap({ ...all, x: all.x + by[0], y: all.y + by[1] }, rest(moving), SNAP / view.z);
        guides = near.lines;
        moving.forEach((f, i) => {
          f.x = round(this.from[i].x + by[0] + near.dx);
          f.y = round(this.from[i].y + by[1] + near.dy);
          reposition(f);
        });
      },
      end(keep) {
        const places = moving.map((f) => ({ path: f.path, ...rectOf(f) }));
        if (keep && !this.copy) return say("place", { places });
        moving.forEach((f, i) => { Object.assign(f, this.from[i]); reposition(f); });
        if (keep) say("copy", { places });
      },
    };
  };
  const resized = (from, dir, dx, dy, least) => {
    const to = { ...from };
    if (dir.includes("e")) to.w = Math.max(least, from.w + dx);
    if (dir.includes("s")) to.h = Math.max(least, from.h + dy);
    if (dir.includes("w")) { to.w = Math.max(least, from.w - dx); to.x = from.x + from.w - to.w; }
    if (dir.includes("n")) { to.h = Math.max(least, from.h - dy); to.y = from.y + from.h - to.h; }
    return to;
  };
  const stretchFrame = (frame, dir) => {
    const from = rectOf(frame);
    drag = {
      kind: "size",
      move(dx, dy, now) {
        let to = resized(from, dir, dx / view.z, dy / view.z, 16);
        const near = now.metaKey ? { dx: 0, dy: 0, lines: [] } : snap(to, rest([frame]), SNAP / view.z, dir);
        guides = near.lines;
        to = resized(from, dir, dx / view.z + near.dx, dy / view.z + near.dy, 16);
        Object.assign(frame, { x: round(to.x), y: round(to.y), w: Math.round(to.w), h: Math.round(to.h) });
        reposition(frame);
      },
      end(keep) {
        if (keep) return say("place", { places: [{ path: frame.path, ...rectOf(frame), sized: true }] });
        Object.assign(frame, from);
        reposition(frame);
      },
    };
  };
  // A frame answers in its own time; the newest wish waits until it has.
  const paced = (send) => {
    let busy = false, next = null;
    return async (wish) => {
      if (busy) { next = wish; return; }
      busy = true;
      do { next = null; await send(wish); wish = next; } while (wish);
      busy = false;
    };
  };
  const grabElement = (event, frame, info, dir) => {
    const spot = within(frame, event.clientX, event.clientY);
    ask(frame, "grab", { node: info.node, ...spot });
    const from = { x: info.box[0], y: info.box[1], w: info.box[2], h: info.box[3] };
    const send = paced(async (wish) => {
      const now = await ask(frame, wish.what, wish.args);
      if (drag && drag.last === wish) drag.last = null;
      if (!now || !drag || drag.frame !== frame) return;
      if (now.box) element.info.box = now.box;
      line = now.line ? { path: frame.path, box: now.line } : null;
      draw();
    });
    drag = {
      kind: "element", frame,
      move(dx, dy, now) {
        const by = [dx / view.z, dy / view.z];
        if (!dir) {
          if (now.shiftKey && info.way === "free") by[Math.abs(dx) > Math.abs(dy) ? 1 : 0] = 0;
          this.last = { what: "drag", args: { dx: by[0], dy: by[1], ...within(frame, now.clientX, now.clientY) } };
          return void send(this.last);
        }
        const to = resized(from, dir, by[0], by[1], 1);
        this.last = { what: "stretch", args: { width: round(to.w), height: round(to.h), dx: to.x - from.x, dy: to.y - from.y } };
        send(this.last);
      },
      async end(keep) {
        line = null;
        frame.dropping = true;
        // Where the pointer let go, though the frame has not come that far yet.
        if (keep && this.last) ask(frame, this.last.what, this.last.args);
        const made = await ask(frame, "drop", { keep });
        frame.dropping = false;
        if (made) {
          edited(frame, made);
          if (element && element.path === frame.path) hold(frame, made.info);
        }
        swap(frame);
      },
    };
  };
  const grabView = () => {
    const from = { ...view };
    drag = { kind: "view", move(dx, dy) { view.x = from.x + dx; view.y = from.y + dy; settle(); }, end() {} };
  };
  const sweepOver = (event) => {
    const before = event.shiftKey ? picked : [];
    const [sx, sy] = [event.clientX, event.clientY];
    drag = {
      kind: "sweep",
      move(dx, dy) {
        sweep = { x: Math.min(sx, sx + dx), y: Math.min(sy, sy + dy), w: Math.abs(dx), h: Math.abs(dy) };
        const [x, y] = toWorld(sweep.x, sweep.y);
        const [w, h] = [sweep.w / view.z, sweep.h / view.z];
        const inside = [...frames.values()]
          .filter((f) => f.x < x + w && f.x + f.w > x && f.y < y + h && f.y + f.h > y).map((f) => f.path);
        picked = [...new Set([...before, ...inside])];
        element = null;
      },
      end() { sweep = null; tell(); },
    };
  };

  const pick = async (frame, x, y) => {
    const info = await ask(frame, "pick", within(frame, x, y));
    hold(frame, info);
    return info;
  };
  let press = null;
  const down = (event) => {
    if (event.button !== 0 && event.button !== 1) return;
    glass.focus({ preventScroll: true });
    if (writing) stopWriting();
    const target = event.target;
    press = { x: event.clientX, y: event.clientY, id: event.pointerId, held: event.buttons, moved: false, then: null };
    glass.setPointerCapture(event.pointerId);
    const dir = target.dataset.dir;
    const frame = target.dataset.path ? frames.get(target.dataset.path) : frameAt(event.clientX, event.clientY);
    if (event.button === 1 || space) { press.start = grabView; return; }
    if (dir) {
      const f = frames.get(element ? element.path : picked[0]);
      press.start = element ? () => grabElement(event, f, element.info, dir) : () => stretchFrame(f, dir);
      return;
    }
    if (stage) {
      press.then = () => frame ? pick(frame, event.clientX, event.clientY) : choose([]);
      press.start = () => frame && grabAt(event, frame);
      return;
    }
    if (!frame) {
      if (!event.shiftKey) choose([]);
      press.start = () => sweepOver(event);
      return;
    }
    const { path } = frame;
    const label = Boolean(target.dataset.path);
    if (event.shiftKey) {
      press.then = () => choose(picked.includes(path) ? picked.filter((one) => one !== path) : [...picked, path]);
      press.start = () => sweepOver(event);
      return;
    }
    if (event.metaKey && !label) {
      press.then = () => pick(frame, event.clientX, event.clientY);
      press.start = () => sweepOver(event);
      return;
    }
    const spot = within(frame, event.clientX, event.clientY);
    const inside = !label && element && element.path === path && element.info && element.info.way &&
      spot.x >= element.info.box[0] && spot.x < element.info.box[0] + element.info.box[2] &&
      spot.y >= element.info.box[1] && spot.y < element.info.box[1] + element.info.box[3];
    if (!picked.includes(path)) choose([path]);
    else if (!label) {
      const alone = picked.length === 1;
      press.then = () => alone ? pick(frame, event.clientX, event.clientY) : choose([path]);
    } else press.then = () => choose([path]);
    press.start = inside ? () => grabElement(event, frame, element.info)
      : () => { if (element) choose([path]); grabFrames(event, picked); };
  };
  // On a stage a drag takes hold of what lies under the pointer, picked before or not.
  const grabAt = async (event, frame) => {
    const held = press, box = element?.path === frame.path && element.info?.way && element.info.box;
    const { x, y } = within(frame, event.clientX, event.clientY);
    const inside = box && x >= box[0] && x < box[0] + box[2] && y >= box[1] && y < box[1] + box[3];
    const info = inside ? element.info : await pick(frame, event.clientX, event.clientY);
    if (press === held && info && info.way) grabElement(event, frame, info);
  };
  const moved = (event) => {
    // The button came up where nobody told the board.
    if (press && press.held && !event.buttons) release(true);
    if (!press) return point(event);
    const dx = event.clientX - press.x, dy = event.clientY - press.y;
    if (!press.moved) {
      if (Math.hypot(dx, dy) < SLOP) return;
      press.moved = true;
      hover = null;
      press.start();
    }
    if (drag) { drag.move(dx, dy, event); draw(); }
  };
  const release = (keep) => {
    const was = press;
    press = null;
    const ended = drag;
    drag = null;
    guides = [];
    if (ended) ended.end(keep);
    else if (keep && was && !was.moved && was.then) was.then();
    draw();
  };
  // What a click would pick, outlined under the pointer.
  let pointing = null;
  const outline = paced(async ({ frame, x, y }) => {
    const found = await ask(frame, "outline", within(frame, x, y));
    if (pointing !== frame || press) return;
    hover = found && !(element && element.path === frame.path && element.info?.node === found.node)
      ? { path: frame.path, box: found.box } : null;
    draw();
  });
  const point = (event) => {
    const frame = event.target.dataset.dir ? null : frameAt(event.clientX, event.clientY);
    pointing = frame;
    const inside = frame && !event.target.dataset.path &&
      (stage || event.metaKey || (picked.length === 1 && picked[0] === frame.path));
    if (inside && frame.port) return outline({ frame, x: event.clientX, y: event.clientY });
    const next = frame && !picked.includes(frame.path) ? { path: frame.path } : null;
    if (JSON.stringify(next) === JSON.stringify(hover)) return;
    hover = next;
    draw();
  };

  const letUse = () => {
    glass.classList.toggle("open", using || presenting || Boolean(writing));
    for (const f of frames.values()) {
      f.box.classList.toggle("open", using || presenting || (writing !== null && writing.path === f.path));
    }
    over.style.display = using || presenting ? "none" : "";
  };
  const write = async (frame, info, x, y) => {
    if (writing) return;
    let spot = x === undefined ? null : within(frame, x, y);
    // A newer frame is about to take the place of this one, so the text is written in that.
    if (frame.next || (frame.stale && frame.runs && !frame.note)) {
      await new Promise((then) => { frame.then = then; });
      if (writing || !element || element.path !== frame.path || !element.info) return;
      info = element.info;
    }
    writing = { path: frame.path, box: null };
    letUse();
    frame.el.focus();
    spot = spot || { x: info.box[0] + 1, y: info.box[1] + 1 };
    const began = await ask(frame, "write", { node: info.node, ...spot });
    if (!began) { writing = null; letUse(); glass.focus({ preventScroll: true }); draw(); swap(frame); }
  };
  const stopWriting = () => {
    const frame = writing && frames.get(writing.path);
    if (frame) ask(frame, "stop", { keep: true });
  };

  const TURNS = {
    ArrowRight: "next", ArrowDown: "next", PageDown: "next", " ": "next", Enter: "next",
    ArrowLeft: "previous", ArrowUp: "previous", PageUp: "previous", Backspace: "previous",
    Home: "first", End: "last", Escape: "end",
  };
  const turn = ({ key, shift, meta }) => {
    const name = key === " " && shift ? "previous" : TURNS[key];
    if (name && (!meta || name === "end")) say("command", { name });
    return Boolean(name);
  };
  const keys = (event) => {
    if (presenting) {
      const { key, shiftKey: shift } = event, meta = event.metaKey || event.ctrlKey || event.altKey;
      if (event.type === "keydown" && turn({ key, shift, meta })) event.preventDefault();
      return;
    }
    if (event.key === " ") { space = event.type === "keydown"; glass.style.cursor = space ? "grab" : ""; }
    if (event.type === "keyup") return;
    const meta = event.metaKey || event.ctrlKey;
    const step = event.shiftKey ? 10 : 1;
    const arrow = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[event.key];
    const key = event.key.toLowerCase();
    let name = null;
    if (meta) {
      name = { z: event.shiftKey ? "redo" : "undo", d: "duplicate", a: "all" }[key];
      if (key === "=" || key === "+") board.zoom({ by: 1 });
      else if (key === "-") board.zoom({ by: -1 });
      else if (key === "0") zoomTo(1);
      else if (key === "1") board.zoom({ fit: true });
      else if (!name) return;
    } else if (event.key === "Escape") {
      if (drag) release(false);
      else if (element) up();
      else choose([]);
    } else if (event.key === "Enter" && element && element.info) {
      write(frames.get(element.path), element.info);
    } else if (event.key === "Backspace" || event.key === "Delete") {
      // A slide goes from the list of them, not with what was thought to be picked on it.
      if (!stage || element) name = "delete";
    } else if (stage && (event.key.startsWith("Page") || (arrow && !element))) name = TURNS[event.key];
    else if (arrow) nudge(...arrow);
    else if (event.key !== " ") return;
    event.preventDefault();
    if (name === "all") { if (!stage) choose([...frames.keys()]); }
    else if (name) say("command", { name });
  };
  // Escape goes out one element at a time, then to the frame.
  const up = async () => {
    const frame = frames.get(element.path);
    const info = element.info ? await ask(frame, "parent", { node: element.info.node }) : null;
    if (info) hold(frame, info); else choose([frame.path]);
  };
  const nudge = async (dx, dy) => {
    if (element && element.info) {
      if (element.info.way !== "free") return;
      const frame = frames.get(element.path), { node, box } = element.info;
      const made = await ask(frame, "set", { node, fields: { ...(dx && { x: box[0] + dx }), ...(dy && { y: box[1] + dy }) } });
      if (made) { edited(frame, made); hold(frame, made.info); }
      return;
    }
    const moving = picked.map((path) => frames.get(path)).filter(Boolean);
    if (!moving.length) return;
    for (const f of moving) { f.x += dx; f.y += dy; reposition(f); }
    draw();
    say("place", { places: moving.map((f) => ({ path: f.path, ...rectOf(f) })) });
  };

  // ---- What the app asks ----
  const board = {
    theme(vars) {
      for (const [name, value] of Object.entries(vars)) document.documentElement.style.setProperty(`--${name}`, value);
    },
    // The shown page's frames, whole each time. `fit` shows them all, on a page's first show.
    // `as` is what the board is of a deck: its "stage", or its "show".
    sync({ frames: list, picked: paths, node, fit, as }) {
      stage = Boolean(as);
      presenting = as === "show";
      PAD = PADS[as || "board"];
      document.body.className = as || "";
      const kept = new Set(list.map((f) => f.path));
      for (const [path, f] of [...frames]) {
        if (kept.has(path)) continue;
        if (stage && list.length && f.el) {
          leave();
          leaving = f.box;
          leaving.style.zIndex = 1000;
        } else f.box.remove();
        if (writing && writing.path === path) { writing = null; letUse(); }
        if (loading === f) { clearTimeout(f.timer); loading = null; }
        frames.delete(path);
      }
      for (const next of list) {
        let f = frames.get(next.path);
        if (!f) {
          f = { path: next.path, waiting: new Map(), asked: 0, rev: null, box: document.createElement("div") };
          f.box.className = "frame";
        }
        // The order of the list is the order they lie in.
        frames.delete(next.path);
        frames.set(next.path, f);
        if (f.box.parentNode !== world) world.append(f.box);
        f.box.style.zIndex = frames.size;
        const moving = drag && drag.moving && drag.moving.includes(f);
        if (!moving) Object.assign(f, { x: next.x, y: next.y, w: next.w, h: next.h });
        f.name = next.name;
        f.look = next.look;
        f.html = next.html;
        f.url = next.url;
        if (f.rev !== next.rev) { f.rev = next.rev; f.stale = next.rev > 0; }
        if (f.note !== next.note) {
          f.note = next.note;
          if (f.noted) f.noted.remove();
          f.noted = null;
          if (next.note) {
            f.noted = document.createElement("div");
            f.noted.className = "note";
            f.noted.textContent = next.note;
            f.box.append(f.noted);
            leave();
          }
        }
        reposition(f);
      }
      picked = picked.filter((path) => frames.has(path));
      if (element && !frames.has(element.path)) element = null;
      if (paths) board.select({ frames: paths, node });
      if (stage) letUse();
      if (fit || (stage && fitted)) show([...frames.values()]);
      settle();
    },
    // From the app's lists. An element is asked for by its place in the file.
    async select({ frames: paths, node, reveal: seen }) {
      picked = paths.filter((path) => frames.has(path));
      element = null;
      const frame = frames.get(picked[0]);
      if (node !== undefined && node !== null && frame) {
        element = { path: frame.path, info: null, want: node };
        if (frame.port && !frame.stale && loading !== frame) await again(frame);
      }
      if (seen && frame) reveal(frame);
      draw();
    },
    zoom({ by, to, fit }) {
      if (fit) return show([...frames.values()]);
      if (to) return zoomTo(to);
      const next = by > 0 ? STEPS.find((z) => z > view.z + 0.001) : STEPS.findLast((z) => z < view.z - 0.001);
      zoomTo(next ?? (by > 0 ? Math.min(FARTHEST, view.z * 2) : view.z / 2));
    },
    // A stylesheet these frames link has changed. One that is loading may have the old one still.
    async restyle({ paths, file, n }) {
      const styled = paths.map((path) => frames.get(path)).filter(Boolean);
      await Promise.all(styled.map((frame) => {
        if (frame.nextPort) frame.nextPort.postMessage({ ask: "restyle", args: { file, n } });
        return ask(frame, "restyle", { file, n });
      }));
      const frame = element && styled.includes(frames.get(element.path)) && frames.get(element.path);
      if (frame && !drag && !writing) again(frame); else draw();
    },
    // Sets fields of the picked element, from the inspector, or its text style.
    async set({ path, node, fields, wear }) {
      const frame = frames.get(path);
      const made = await (wear ? ask(frame, "wear", { node, ...wear }) : ask(frame, "set", { node, fields }));
      if (!made) return;
      edited(frame, made);
      if (made.refused.length) say("refused", { fields: made.refused });
      // The field was left for another element, which stays picked.
      if (element && element.path === path && element.info?.node === node) hold(frame, made.info);
    },
    use(on) {
      using = on;
      hover = null;
      letUse();
      cull();
      draw();
      if (!on) glass.focus({ preventScroll: true });
    },
    async boxes({ path, nodes }) {
      const boxes = await ask(frames.get(path), "boxes", { nodes });
      if (boxes) say("boxes", { path, boxes: nodes.map((node, i) => [node, boxes[i]]) });
    },
    // Without an address the frame has no picture, and goes on running.
    picture({ path, look, url }) {
      const f = frames.get(path);
      if (!f || f.look !== look) return;
      if (!url) {
        if (f.picture) f.picture.remove();
        f.picture = null;
        f.pictured = look;
        return cull();
      }
      const img = new Image();
      // Not once decoded: a window nobody sees never says so.
      img.onload = () => {
        if (f.look !== look || frames.get(path) !== f) return;
        if (f.picture) f.picture.remove();
        f.picture = img;
        f.pictured = look;
        f.box.append(img);
        cull();
      };
      img.onerror = () => board.picture({ path, look });
      img.src = url;
    },
    focus() { glass.focus({ preventScroll: true }); },
    // In the show the slide has to answer too: WebKit may run it in a process of its own.
    async ping() {
      const [slide] = presenting ? frames.values() : [];
      if (slide && !slide.note && loading !== slide && !(await ask(slide, "here"))) return;
      say("alive");
    },
  };
  globalThis.board = board;

  const begin = () => {
    [world, glass, over, dots] = ["world", "glass", "over", "dots"].map((id) => document.getElementById(id));
    // Labels and handles lie over the glass and act with it.
    for (const el of [glass, over]) {
      el.addEventListener("pointerdown", down);
      el.addEventListener("dblclick", async (event) => {
        const frame = !event.target.dataset.dir && !event.target.dataset.path && frameAt(event.clientX, event.clientY);
        if (!frame) return;
        const { clientX: x, clientY: y } = event;
        const info = await pick(frame, x, y);
        if (info) write(frame, info, x, y);
      });
    }
    addEventListener("pointermove", moved);
    addEventListener("pointerup", (event) => {
      if (press && press.id === event.pointerId) release(true);
    });
    addEventListener("pointercancel", () => press && release(false));
    // While someone writes the glass is open, and a click beside the frame lands here. In the
    // show it is open too, and beside the slide a click means what it does on it.
    document.body.addEventListener("click", (event) => {
      if (presenting && event.button === 0) say("command", { name: "next" });
    });
    document.body.addEventListener("pointerdown", (event) => {
      if (writing && !glass.contains(event.target) && !over.contains(event.target)) stopWriting();
    });
    document.addEventListener("pointerleave", () => { if (hover) { hover = null; draw(); } });
    addEventListener("keydown", keys);
    addEventListener("keyup", keys);
    addEventListener("blur", () => { space = false; glass.style.cursor = ""; });
    addEventListener("wheel", (event) => {
      event.preventDefault();
      if (presenting) return;
      if (event.ctrlKey || event.metaKey) {
        return zoomBy({ dy: event.deltaY, mode: event.deltaMode, pinch: event.ctrlKey }, event.clientX, event.clientY);
      }
      const unit = event.deltaMode === 1 ? 16 : 1;
      const across = event.shiftKey && !event.deltaX;
      view.x -= (across ? event.deltaY : event.deltaX) * unit;
      view.y -= (across ? 0 : event.deltaY) * unit;
      settle();
    }, { passive: false });
    let pinched = 1;
    addEventListener("gesturestart", (event) => { event.preventDefault(); pinched = view.z; }, { passive: false });
    addEventListener("gesturechange", (event) => {
      event.preventDefault();
      if (!presenting) zoomTo(pinched * event.scale, event.clientX, event.clientY);
    }, { passive: false });
    addEventListener("gestureend", (event) => event.preventDefault(), { passive: false });
    addEventListener("contextmenu", (event) => event.preventDefault());
    addEventListener("resize", () => stage && fitted ? show([...frames.values()]) : settle());
    say("ready");
  };
  if (document.readyState === "loading") addEventListener("DOMContentLoaded", begin, { once: true });
  else begin();
})();
