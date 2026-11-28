import type { CSSProperties, ReactNode } from "react";
import { ChevronDown, Eye, Lock, Play, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import { ZOOM_LEVELS, type LayerProps } from "./frameModel";

export interface InspectorTarget {
  /** "Frame" or the layer's name. */
  label: string;
  props: LayerProps;
}

/**
 * The inspector: who is in the file, the Design/Prototype tabs with the
 * zoom, and the selection's Position, Layout, Appearance, Fill and Stroke.
 * It only reads; changes go through the chat.
 */
export function DesignInspector({
  people,
  zoom,
  onZoom,
  target,
}: {
  people: ReactNode;
  zoom: number;
  onZoom: (zoom: number) => void;
  target: InspectorTarget | null;
}) {
  const props = target?.props ?? {};
  return (
    <div className="flex shrink-0 flex-col">
      <div className="flex h-[52px] shrink-0 items-center gap-2 px-3">
        <span className="flex" aria-label="In this file">
          {people}
        </span>
        <Button
          variant="ghost"
          size="icon-xs"
          className="ml-auto"
          aria-label="Present"
          disabled
        >
          <Play />
        </Button>
        <Button variant="secondary" size="sm" disabled>
          Share
        </Button>
      </div>
      <div
        role="tablist"
        aria-label="Inspector"
        className="flex h-9 shrink-0 items-center gap-0.5 px-2.5"
      >
        <span
          role="tab"
          aria-selected="true"
          className="flex h-6 items-center rounded-control-sm bg-item px-2 text-xs font-medium text-foreground"
        >
          Design
        </span>
        <span
          role="tab"
          aria-selected="false"
          aria-disabled="true"
          className="flex h-6 items-center rounded-control-sm px-2 text-xs font-medium text-subtle-foreground opacity-60"
        >
          Prototype
        </span>
        <span className="ml-auto">
          <DropdownMenu>
            <DropdownMenuTrigger
              render={<Button variant="ghost" size="xs" aria-label="Zoom" />}
            >
              {Math.round(zoom * 100)}%
              <ChevronDown />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {ZOOM_LEVELS.map((level) => (
                <DropdownMenuItem key={level} onClick={() => onZoom(level)}>
                  {Math.round(level * 100)}%
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </span>
      </div>

      {target ? (
        <>
          <PropSection title="Position">
            <PropGrid>
              <PropField label="X" value={props.x} />
              <PropField label="Y" value={props.y} />
            </PropGrid>
          </PropSection>
          <PropSection title="Layout">
            <PropGrid>
              <PropField label="W" value={props.width} />
              <PropField label="H" value={props.height} />
              <span
                className="grid h-[26px] w-6 place-items-center text-subtle-foreground"
                aria-hidden="true"
              >
                <Lock className="size-[13px]" />
              </span>
            </PropGrid>
          </PropSection>
          <PropSection title="Appearance" action={<Eye />}>
            <PropGrid>
              <PropField
                label="Opacity"
                glyph="◐"
                value={
                  props.opacity === undefined
                    ? "100%"
                    : `${Math.round(props.opacity * 100)}%`
                }
              />
              <PropField
                label="Corner radius"
                glyph="⌜"
                value={props.radius ?? 0}
              />
            </PropGrid>
          </PropSection>
          <PropSection title="Fill" action={<Plus />}>
            {props.fill ? <PaintRow paint={props.fill} /> : null}
          </PropSection>
          <PropSection title="Stroke" action={<Plus />} last>
            {props.stroke ? <PaintRow paint={props.stroke} /> : null}
          </PropSection>
        </>
      ) : (
        <p className="border-t border-hair px-3 py-3 text-xs text-subtle-foreground">
          Select a frame or a layer to see its properties.
        </p>
      )}
    </div>
  );
}

function PropSection({
  title,
  action,
  last,
  children,
}: {
  title: string;
  action?: ReactNode;
  last?: boolean;
  children?: ReactNode;
}) {
  return (
    <section
      aria-label={title}
      className={cn(
        "flex flex-col gap-1.5 border-t border-hair px-3 pt-0.5",
        last ? "pb-0.5" : "pb-2.5",
      )}
    >
      <h3 className="-mb-1 flex h-8 items-center text-xs font-semibold text-foreground">
        {title}
        {action ? (
          <span
            className="-mr-1 ml-auto grid size-[22px] place-items-center text-icon [&_svg]:size-[13px]"
            aria-hidden="true"
          >
            {action}
          </span>
        ) : null}
      </h3>
      {children}
    </section>
  );
}

function PropGrid({ children }: { children: ReactNode }) {
  return (
    <div className="grid grid-cols-[1fr_1fr_24px] items-center gap-1.5">
      {children}
    </div>
  );
}

function format(value: number | string | undefined): string {
  if (value === undefined) return "–";
  if (typeof value === "string") return value;
  return String(Math.round(value * 100) / 100);
}

function PropField({
  label,
  glyph,
  value,
}: {
  label: string;
  glyph?: string;
  value: number | string | undefined;
}) {
  return (
    <span
      aria-label={label}
      className="flex h-[26px] min-w-0 items-center gap-1.75 rounded-control-sm bg-item px-2 text-xs text-foreground tabular-nums"
    >
      <i
        className="w-[11px] shrink-0 text-center text-xs text-subtle-foreground not-italic"
        aria-hidden="true"
      >
        {glyph ?? label}
      </i>
      <span className="truncate">{format(value)}</span>
    </span>
  );
}

function PaintRow({ paint }: { paint: string }) {
  const isColor = !paint.startsWith("url(") && paint !== "none";
  return (
    <div className="grid grid-cols-[1fr_1fr_24px] items-center gap-1.5">
      <span className="col-span-2 flex h-[26px] min-w-0 items-center gap-1.75 rounded-control-sm bg-item px-2 text-xs text-foreground">
        <i
          aria-hidden="true"
          className="-ml-[3px] size-4 shrink-0 rounded-sm bg-(--swatch) ring-1 ring-hair ring-inset"
          style={isColor ? ({ "--swatch": paint } as CSSProperties) : undefined}
        />
        <span className="truncate font-mono">{paint}</span>
      </span>
    </div>
  );
}
