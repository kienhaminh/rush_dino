import type { ReactNode } from "react";
import {
  Code2,
  Frame,
  MessageCircle,
  MousePointer2,
  PenTool,
  Pencil,
  Square,
  Type,
} from "lucide-react";
import { cn } from "@/lib/utils";
import type { FrameKind } from "./api";
import type { LayerProps, PlacedFrame } from "./frameModel";

/** Canvas units of empty space around the frames. */
const MARGIN = 60;

export interface CanvasFrame extends PlacedFrame {
  content?: string;
  /** Why the frame is not drawn: too large, unreadable. */
  notice?: string;
}

/**
 * The canvas: the page's frames stacked at the chosen zoom, each with its
 * name above it. Frames are drawn without running their code: SVG as an
 * image, HTML in a sandboxed frame with scripts off.
 */
export function DesignCanvas({
  frames,
  zoom,
  selectedFrame,
  selectedLayerBox,
  onSelectFrame,
  emptyState,
}: {
  frames: CanvasFrame[];
  zoom: number;
  selectedFrame: string | null;
  /** The selected SVG layer's declared box, in the frame's own units. */
  selectedLayerBox?: LayerProps | null;
  onSelectFrame: (path: string | null) => void;
  emptyState?: ReactNode;
}) {
  const width =
    Math.max(0, ...frames.map((item) => item.size.width)) * zoom + MARGIN * 2;
  const last = frames[frames.length - 1];
  const height = last
    ? (last.y + last.size.height) * zoom + MARGIN * 2 + 24
    : 0;

  return (
    <section
      aria-label="Canvas"
      className="relative min-w-0 flex-1 overflow-hidden bg-item"
    >
      <div
        className="absolute inset-0 overflow-auto"
        onClick={(event) => {
          if (event.target === event.currentTarget) onSelectFrame(null);
        }}
      >
        {frames.length === 0 ? (
          <div className="flex h-full items-center justify-center p-6">
            {emptyState}
          </div>
        ) : (
          <div
            className="relative"
            style={{ width, height }}
            onClick={(event) => {
              if (event.target === event.currentTarget) onSelectFrame(null);
            }}
          >
            {frames.map((item) => (
              <CanvasFrameView
                key={item.frame.path}
                item={item}
                zoom={zoom}
                selected={selectedFrame === item.frame.path}
                layerBox={
                  selectedFrame === item.frame.path ? selectedLayerBox : null
                }
                onSelect={() => onSelectFrame(item.frame.path)}
              />
            ))}
          </div>
        )}
      </div>
      <CanvasToolbar />
    </section>
  );
}

function CanvasFrameView({
  item,
  zoom,
  selected,
  layerBox,
  onSelect,
}: {
  item: CanvasFrame;
  zoom: number;
  selected: boolean;
  layerBox?: LayerProps | null;
  onSelect: () => void;
}) {
  const left = MARGIN + item.x * zoom;
  const top = MARGIN + 20 + item.y * zoom;
  const width = item.size.width * zoom;
  const height = item.size.height * zoom;
  const box =
    layerBox &&
    layerBox.x !== undefined &&
    layerBox.y !== undefined &&
    layerBox.width !== undefined &&
    layerBox.height !== undefined
      ? layerBox
      : null;
  const outlined = box ?? (selected ? { x: 0, y: 0, ...item.size } : null);
  return (
    <>
      <button
        type="button"
        className={cn(
          "absolute text-xs leading-3.5 whitespace-nowrap",
          selected ? "text-signal" : "text-subtle-foreground",
        )}
        style={{ left, top: top - 20 }}
        onClick={onSelect}
      >
        {item.frame.name}
      </button>
      <div
        role="button"
        tabIndex={0}
        aria-label={`Frame ${item.frame.name}`}
        aria-pressed={selected}
        className="absolute overflow-hidden bg-white"
        style={{ left, top, width, height }}
        onClick={onSelect}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            onSelect();
          }
        }}
      >
        {item.content !== undefined ? (
          <FrameContent
            kind={item.frame.kind}
            content={item.content}
            name={item.frame.name}
            width={item.size.width}
            height={item.size.height}
            zoom={zoom}
          />
        ) : (
          <div className="flex h-full items-center justify-center p-3 text-center text-xs text-subtle-foreground">
            {item.notice ?? "Loading…"}
          </div>
        )}
        {/* Clicks land on the frame, never inside the drawn markup. */}
        <span className="absolute inset-0" aria-hidden="true" />
      </div>
      {outlined ? (
        <>
          <span
            aria-hidden="true"
            className="pointer-events-none absolute ring-2 ring-signal"
            style={{
              left: left + outlined.x! * zoom,
              top: top + outlined.y! * zoom,
              width: outlined.width! * zoom,
              height: outlined.height! * zoom,
            }}
          >
            {[
              "-left-1 -top-1",
              "-right-1 -top-1",
              "-left-1 -bottom-1",
              "-right-1 -bottom-1",
            ].map((corner) => (
              <i
                key={corner}
                className={cn(
                  "absolute size-[7px] bg-white ring-2 ring-signal",
                  corner,
                )}
              />
            ))}
          </span>
          <span
            className="pointer-events-none absolute h-[18px] -translate-x-1/2 rounded-sm bg-signal px-1.5 text-xs leading-4.5 font-medium whitespace-nowrap text-white tabular-nums"
            style={{
              left: left + (outlined.x! + outlined.width! / 2) * zoom,
              top: top + (outlined.y! + outlined.height!) * zoom + 7,
            }}
          >
            {Math.round(outlined.width!)} × {Math.round(outlined.height!)}
          </span>
        </>
      ) : null}
    </>
  );
}

function FrameContent({
  kind,
  content,
  name,
  width,
  height,
  zoom,
}: {
  kind: FrameKind;
  content: string;
  name: string;
  width: number;
  height: number;
  zoom: number;
}) {
  if (kind === "svg") {
    // A data URL: an <img> never runs a script inside the SVG.
    return (
      <img
        src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(content)}`}
        alt={name}
        draggable={false}
        className="block size-full select-none"
      />
    );
  }
  return (
    <iframe
      title={name}
      // No allow-scripts and no allow-same-origin: the markup never runs code
      // and never reaches the app's origin.
      sandbox=""
      srcDoc={content}
      tabIndex={-1}
      className="pointer-events-none block origin-top-left border-0"
      style={{ width, height, transform: `scale(${zoom})` }}
    />
  );
}

const TOOLS = [
  { label: "Move", icon: MousePointer2, active: true },
  { label: "Frame", icon: Frame },
  { label: "Rectangle", icon: Square },
  { label: "Pen", icon: PenTool },
  { label: "Text", icon: Type },
  { label: "Comment", icon: MessageCircle },
];

/** The tool dock. Drawing is the bots' job, so only Move is live. */
function CanvasToolbar() {
  return (
    <div
      role="toolbar"
      aria-label="Tools"
      className="absolute bottom-3.5 left-1/2 flex -translate-x-1/2 items-center gap-0.5 rounded-xl bg-popover p-1.25 shadow-float"
    >
      {TOOLS.map(({ label, icon: Icon, active }) => (
        <button
          key={label}
          type="button"
          aria-label={label}
          title={active ? label : `${label} — ask Main in the chat`}
          aria-pressed={active ? "true" : "false"}
          disabled={!active}
          className={cn(
            "flex h-[30px] min-w-[30px] items-center justify-center rounded-track px-1.75",
            active
              ? "bg-signal text-white"
              : "text-foreground disabled:opacity-60",
          )}
        >
          <Icon className="size-4" />
        </button>
      ))}
      <span className="mx-1 h-[18px] w-px bg-hair-strong" aria-hidden="true" />
      <span className="flex rounded-lg bg-item p-0.5">
        <span
          className="flex h-[26px] min-w-7 items-center justify-center rounded-md bg-popover px-1.5 text-foreground shadow-control"
          aria-label="Design mode"
          title="Design mode"
        >
          <Pencil className="size-4" />
        </span>
        <span
          className="flex h-[26px] min-w-7 items-center justify-center rounded-md px-1.5 text-subtle-foreground opacity-60"
          aria-label="Dev mode"
          title="Dev mode"
        >
          <Code2 className="size-4" />
        </span>
      </span>
    </div>
  );
}
