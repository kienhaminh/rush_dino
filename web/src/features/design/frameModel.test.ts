import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { parseFrame, findLayer, layoutFrames, stripDesignHeader, FRAME_GAP } =
  await import("./frameModel");

test("a frame's size comes from SVG attributes, its viewBox, HTML meta, or the default", () => {
  expect(
    parseFrame(
      '<svg xmlns="http://www.w3.org/2000/svg" width="620px" height="480"/>',
      "svg",
    ).size,
  ).toEqual({ width: 620, height: 480 });
  expect(
    parseFrame(
      '<svg xmlns="http://www.w3.org/2000/svg" width="100%" viewBox="0 0 1440 720"/>',
      "svg",
    ).size,
  ).toEqual({ width: 1440, height: 720 });
  expect(
    parseFrame(
      '<html><head><meta name="frame-size" content="1280x800"></head><body></body></html>',
      "html",
    ).size,
  ).toEqual({ width: 1280, height: 800 });
  expect(parseFrame("<html><body><p>x</p></body></html>", "html").size).toEqual(
    { width: 1440, height: 900 },
  );
  expect(parseFrame("<svg", "svg")).toEqual({
    size: { width: 1440, height: 900 },
    layers: [],
  });
});

test("layers are named elements, skip scripts and styles, and carry SVG attributes", () => {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
    <style>.a{}</style><script>alert(1)</script>
    <g data-name="Hero"><rect id="Shot" x="10" y="20" width="30" height="40" rx="6" fill="#126fd4" opacity="0.5"/>
    <text>Bots that ship</text><circle cx="50" cy="50" r="5" stroke="#000"/></g></svg>`;
  const { layers } = parseFrame(svg, "svg");
  expect(layers.map((layer) => layer.name)).toEqual(["Hero"]);
  expect(layers[0].kind).toBe("group");
  expect(layers[0].children.map((layer) => [layer.name, layer.kind])).toEqual([
    ["Shot", "shape"],
    ["Bots that ship", "text"],
    ["circle", "shape"],
  ]);
  expect(findLayer(layers, "0.0")?.props).toEqual({
    x: 10,
    y: 20,
    width: 30,
    height: 40,
    opacity: 0.5,
    radius: 6,
    fill: "#126fd4",
  });
  expect(findLayer(layers, "0.2")?.props).toEqual({
    x: 45,
    y: 45,
    width: 10,
    height: 10,
    stroke: "#000",
  });

  const html = parseFrame(
    '<html><body><nav aria-label="Nav"><a>Docs</a></nav><script>x()</script></body></html>',
    "html",
  );
  expect(html.layers.map((layer) => layer.name)).toEqual(["Nav"]);
  expect(html.layers[0].props).toEqual({});
});

test("frames stack down the page and the prompt header is hidden from the chat", () => {
  const frames = [
    { path: "a.svg", page: "P", name: "a", kind: "svg" as const, bytes: 1 },
    { path: "b.svg", page: "P", name: "b", kind: "svg" as const, bytes: 1 },
  ];
  const placed = layoutFrames(
    frames,
    new Map([["a.svg", { width: 10, height: 300 }]]),
  );
  expect(placed.map((item) => item.y)).toEqual([0, 300 + FRAME_GAP]);
  expect(placed[1].size).toEqual({ width: 1440, height: 900 });
  expect(
    stripDesignHeader(
      "[Design file: L | Folder: /d | Page: P | Frame: a | Mission: m]\n\nMake it dark",
    ),
  ).toBe("Make it dark");
  expect(stripDesignHeader("plain")).toBe("plain");
});
