import type { DesignFrame, FrameKind } from "./api";

/** A frame without a declared size (docs/features/space-design.md). */
export const DEFAULT_FRAME_SIZE = { width: 1440, height: 900 } as const;
/** Canvas units between two frames stacked on a page. */
export const FRAME_GAP = 120;
/** The zoom levels the inspector offers. */
export const ZOOM_LEVELS = [0.1, 0.25, 0.4, 0.5, 0.75, 1] as const;

export interface FrameSize {
  width: number;
  height: number;
}

export type LayerKind = "frame" | "group" | "text" | "image" | "shape";

export interface Layer {
  /** Child indexes from the frame root, joined by dots: "0.2.1". */
  id: string;
  name: string;
  tag: string;
  kind: LayerKind;
  children: Layer[];
  /** What an SVG element's own attributes declare, for the inspector. */
  props: LayerProps;
}

export interface LayerProps {
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  opacity?: number;
  radius?: number;
  fill?: string;
  stroke?: string;
}

export interface ParsedFrame {
  size: FrameSize;
  layers: Layer[];
}

const SKIPPED = new Set([
  "script",
  "style",
  "meta",
  "link",
  "title",
  "head",
  "defs",
  "noscript",
  "template",
  "desc",
  "metadata",
  "lineargradient",
  "radialgradient",
  "clippath",
  "mask",
  "filter",
  "symbol",
  "br",
  "wbr",
]);
const TEXT_TAGS = new Set([
  "text",
  "tspan",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "p",
  "span",
  "a",
  "label",
  "strong",
  "em",
  "small",
  "li",
]);
const IMAGE_TAGS = new Set(["img", "image", "picture", "video", "canvas"]);
const SHAPE_TAGS = new Set([
  "rect",
  "circle",
  "ellipse",
  "path",
  "line",
  "polyline",
  "polygon",
  "hr",
]);
const MAX_DEPTH = 6;
const MAX_LAYERS = 400;

function num(value: string | null | undefined): number | undefined {
  if (value == null) return undefined;
  const parsed = Number.parseFloat(value.trim());
  return Number.isFinite(parsed) ? parsed : undefined;
}

function positive(value: number | undefined): number | undefined {
  return value !== undefined && value > 0 ? value : undefined;
}

/** The frame's declared size: SVG `width`/`height` or `viewBox`, HTML `<meta name="frame-size">`. */
export function frameSize(root: Element | null, doc: Document): FrameSize {
  if (root && root.tagName.toLowerCase() === "svg") {
    const viewBox = (root.getAttribute("viewBox") ?? "")
      .trim()
      .split(/[\s,]+/)
      .map(Number);
    const vbWidth = viewBox.length === 4 ? positive(viewBox[2]) : undefined;
    const vbHeight = viewBox.length === 4 ? positive(viewBox[3]) : undefined;
    const rawWidth = root.getAttribute("width") ?? "";
    const rawHeight = root.getAttribute("height") ?? "";
    const width = rawWidth.includes("%") ? undefined : positive(num(rawWidth));
    const height = rawHeight.includes("%")
      ? undefined
      : positive(num(rawHeight));
    return {
      width: width ?? vbWidth ?? DEFAULT_FRAME_SIZE.width,
      height: height ?? vbHeight ?? DEFAULT_FRAME_SIZE.height,
    };
  }
  const meta = doc
    .querySelector('meta[name="frame-size"]')
    ?.getAttribute("content");
  const match = meta
    ?.trim()
    .match(/^(\d+(?:\.\d+)?)\s*[x×]\s*(\d+(?:\.\d+)?)$/i);
  if (match) {
    const width = positive(Number(match[1]));
    const height = positive(Number(match[2]));
    if (width && height) return { width, height };
  }
  return { ...DEFAULT_FRAME_SIZE };
}

function layerKind(element: Element, hasChildren: boolean): LayerKind {
  const tag = element.tagName.toLowerCase();
  if (TEXT_TAGS.has(tag) && !hasChildren) return "text";
  if (IMAGE_TAGS.has(tag)) return "image";
  if (SHAPE_TAGS.has(tag)) return "shape";
  if (tag === "svg") return "frame";
  return hasChildren ? "group" : TEXT_TAGS.has(tag) ? "text" : "shape";
}

function layerName(element: Element): string {
  const named =
    element.getAttribute("data-name") ??
    element.getAttribute("id") ??
    element.getAttribute("aria-label");
  if (named?.trim()) return named.trim();
  const tag = element.tagName.toLowerCase();
  if (TEXT_TAGS.has(tag)) {
    const text = element.textContent?.replace(/\s+/g, " ").trim();
    if (text) return text.length > 32 ? `${text.slice(0, 31)}…` : text;
  }
  return tag;
}

function svgProps(element: Element): LayerProps {
  if (element.namespaceURI !== "http://www.w3.org/2000/svg") return {};
  const attr = (name: string) => element.getAttribute(name);
  const r = num(attr("r"));
  const props: LayerProps = {
    x:
      num(attr("x")) ??
      (r !== undefined ? (num(attr("cx")) ?? 0) - r : undefined),
    y:
      num(attr("y")) ??
      (r !== undefined ? (num(attr("cy")) ?? 0) - r : undefined),
    width: num(attr("width")) ?? (r !== undefined ? r * 2 : undefined),
    height: num(attr("height")) ?? (r !== undefined ? r * 2 : undefined),
    opacity: num(attr("opacity")),
    radius: num(attr("rx")),
    fill: attr("fill") ?? undefined,
    stroke: attr("stroke") ?? undefined,
  };
  return Object.fromEntries(
    Object.entries(props).filter(([, value]) => value !== undefined),
  ) as LayerProps;
}

function walk(
  parent: Element,
  prefix: string,
  depth: number,
  budget: { left: number },
): Layer[] {
  const layers: Layer[] = [];
  let index = 0;
  for (const element of Array.from(parent.children)) {
    if (budget.left <= 0) break;
    if (SKIPPED.has(element.tagName.toLowerCase())) continue;
    budget.left -= 1;
    const id = prefix ? `${prefix}.${index}` : String(index);
    index += 1;
    const children =
      depth < MAX_DEPTH ? walk(element, id, depth + 1, budget) : [];
    layers.push({
      id,
      name: layerName(element),
      tag: element.tagName.toLowerCase(),
      kind: layerKind(element, children.length > 0),
      children,
      props: svgProps(element),
    });
  }
  return layers;
}

/** Reads a frame's size and layers from its markup without running it. */
export function parseFrame(content: string, kind: FrameKind): ParsedFrame {
  const doc = new DOMParser().parseFromString(
    content,
    kind === "svg" ? "image/svg+xml" : "text/html",
  );
  const root = kind === "svg" ? doc.documentElement : doc.body;
  const valid =
    root &&
    root.tagName.toLowerCase() !== "parsererror" &&
    !doc.querySelector("parsererror");
  if (!valid) return { size: { ...DEFAULT_FRAME_SIZE }, layers: [] };
  return {
    size: frameSize(kind === "svg" ? root : null, doc),
    layers: walk(root, "", 0, { left: MAX_LAYERS }),
  };
}

export function findLayer(layers: Layer[], id: string): Layer | undefined {
  for (const layer of layers) {
    if (layer.id === id) return layer;
    const found = findLayer(layer.children, id);
    if (found) return found;
  }
  return undefined;
}

export interface PlacedFrame {
  frame: DesignFrame;
  x: number;
  y: number;
  size: FrameSize;
}

/** Frames of one page stacked top to bottom, in canvas units. */
export function layoutFrames(
  frames: DesignFrame[],
  sizes: ReadonlyMap<string, FrameSize>,
): PlacedFrame[] {
  let y = 0;
  return frames.map((frame) => {
    const size = sizes.get(frame.path) ?? DEFAULT_FRAME_SIZE;
    const placed = { frame, x: 0, y, size };
    y += size.height + FRAME_GAP;
    return placed;
  });
}

/** Main's messages carry a `[Design file: …]` header line; the screen shows what the operator typed. */
export function stripDesignHeader(content: string): string {
  return content.replace(/^\[Design file: [^\n]*\]\n\n/, "");
}

/** A tool name as a step label: `file_read` → "File read". */
export function stepLabel(tool: string): string {
  const words = tool.replace(/[_-]+/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : tool;
}
