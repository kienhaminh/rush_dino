import { useState, type CSSProperties, type ReactNode } from "react";
import {
  ChevronDown,
  ChevronRight,
  Component,
  Frame,
  Image as ImageIcon,
  PanelLeft,
  Plus,
  Search,
  Shapes,
  Type,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ErrorNotice } from "@/components/AsyncContent";
import { cn } from "@/lib/utils";
import type { DesignFile, DesignPage } from "./api";
import type { Layer, LayerKind } from "./frameModel";

const LAYER_ICONS: Record<LayerKind, typeof Frame> = {
  frame: Frame,
  group: Component,
  text: Type,
  image: ImageIcon,
  shape: Shapes,
};

/** A layer row in the tree: a frame row (depth 0) or one of its parsed elements. */
export interface LayerTreeFrame {
  path: string;
  name: string;
  layers: Layer[];
}

/**
 * The left panel: the design file (switch or register one), File/Assets tabs,
 * the Pages list and the Layers tree of the selected page.
 */
export function DesignFilePanel({
  files,
  file,
  pages,
  selectedPage,
  onSelectPage,
  frames,
  selectedFrame,
  selectedLayer,
  onSelectFrame,
  onSelectLayer,
  onSelectFile,
  onRegister,
  registering,
  registerError,
}: {
  files: DesignFile[];
  file: DesignFile;
  pages: DesignPage[];
  selectedPage: string | null;
  onSelectPage: (page: string) => void;
  frames: LayerTreeFrame[];
  selectedFrame: string | null;
  selectedLayer: string | null;
  onSelectFrame: (path: string) => void;
  onSelectLayer: (path: string, layerId: string) => void;
  onSelectFile: (id: string) => void;
  onRegister: (input: { path: string; name?: string }) => void;
  registering: boolean;
  registerError: unknown;
}) {
  const [adding, setAdding] = useState(false);
  return (
    <nav
      aria-label="File"
      className="flex min-h-0 w-[236px] shrink-0 flex-col border-r border-hair bg-background"
    >
      <div className="flex h-[52px] shrink-0 items-center gap-2 pr-2.5 pl-3.5">
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <button type="button" aria-label={`Design file ${file.name}`} />
            }
          >
            <span className="flex min-w-0 flex-col items-start text-left">
              <span className="flex items-center gap-1 text-sm leading-4.25 font-semibold text-foreground">
                <span className="truncate">{file.name}</span>
                <ChevronDown className="size-[11px] text-subtle-foreground" />
              </span>
              <small
                className="max-w-[170px] truncate text-xs leading-3.5 text-subtle-foreground"
                title={file.path}
              >
                {file.path}
              </small>
            </span>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="min-w-56">
            {files.map((item) => (
              <DropdownMenuItem
                key={item.id}
                onClick={() => onSelectFile(item.id)}
              >
                {item.name}
              </DropdownMenuItem>
            ))}
            <DropdownMenuSeparator />
            <DropdownMenuItem onClick={() => setAdding(true)}>
              <Plus /> New design file…
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        <Button
          variant="ghost"
          size="icon-xs"
          className="ml-auto"
          aria-label="Collapse panel"
          disabled
        >
          <PanelLeft />
        </Button>
      </div>

      {adding ? (
        <div className="border-t border-hair px-3 py-2">
          <RegisterFileForm
            onSubmit={(input) => {
              onRegister(input);
              setAdding(false);
            }}
            onCancel={() => setAdding(false)}
            pending={registering}
          />
        </div>
      ) : null}
      <ErrorNotice error={registerError} />

      <div
        role="tablist"
        aria-label="Left panel"
        className="flex h-9 shrink-0 items-center gap-0.5 px-2"
      >
        <PanelTab selected>File</PanelTab>
        <PanelTab disabled>Assets</PanelTab>
        <Button
          variant="ghost"
          size="icon-xs"
          className="ml-auto"
          aria-label="Search layers"
          disabled
        >
          <Search />
        </Button>
      </div>

      <section
        aria-label="Pages"
        className="flex shrink-0 flex-col border-t border-hair px-2 pt-1 pb-2"
      >
        <SectionTitle>Pages</SectionTitle>
        {pages.length === 0 ? (
          <p className="px-1.5 py-1 text-xs text-subtle-foreground">
            No frames yet. Ask Main to draw one.
          </p>
        ) : (
          pages.map((page) => (
            <button
              key={page.folder}
              type="button"
              aria-current={page.folder === selectedPage ? "true" : undefined}
              onClick={() => onSelectPage(page.folder)}
              className={cn(
                "flex h-7 items-center gap-2 rounded-control-sm px-2 text-left text-xs transition-colors hover:bg-muted",
                page.folder === selectedPage
                  ? "bg-item font-medium text-foreground"
                  : "text-muted-foreground",
              )}
            >
              <span className="truncate">{page.name}</span>
              <span className="ml-auto text-xs text-subtle-foreground tabular-nums">
                {page.frames.length}
              </span>
            </button>
          ))
        )}
      </section>

      <section
        aria-label="Layers"
        className="flex min-h-0 flex-1 flex-col overflow-auto border-t border-hair px-2 pt-1 pb-2"
      >
        <SectionTitle>Layers</SectionTitle>
        <ul role="tree" aria-label="Layers" className="flex flex-col">
          {frames.map((frame) => (
            <FrameLayerRow
              key={frame.path}
              frame={frame}
              selected={selectedFrame === frame.path && !selectedLayer}
              selectedLayer={
                selectedFrame === frame.path ? selectedLayer : null
              }
              onSelectFrame={() => onSelectFrame(frame.path)}
              onSelectLayer={(layerId) => onSelectLayer(frame.path, layerId)}
            />
          ))}
        </ul>
      </section>
    </nav>
  );
}

function PanelTab({
  selected,
  disabled,
  children,
}: {
  selected?: boolean;
  disabled?: boolean;
  children: ReactNode;
}) {
  return (
    <span
      role="tab"
      aria-selected={selected ? "true" : "false"}
      aria-disabled={disabled ? "true" : undefined}
      className={cn(
        "flex h-6 items-center rounded-control-sm px-2 text-xs font-medium",
        selected ? "bg-item text-foreground" : "text-subtle-foreground",
        disabled && "opacity-60",
      )}
    >
      {children}
    </span>
  );
}

function SectionTitle({ children }: { children: ReactNode }) {
  return (
    <h2 className="flex h-8 items-center pr-0.5 pl-1.5 text-xs font-semibold text-foreground">
      {children}
    </h2>
  );
}

function FrameLayerRow({
  frame,
  selected,
  selectedLayer,
  onSelectFrame,
  onSelectLayer,
}: {
  frame: LayerTreeFrame;
  selected: boolean;
  selectedLayer: string | null;
  onSelectFrame: () => void;
  onSelectLayer: (layerId: string) => void;
}) {
  const [open, setOpen] = useState(true);
  return (
    <li role="treeitem" aria-expanded={open} aria-selected={selected}>
      <TreeRow
        depth={0}
        icon={Frame}
        label={frame.name}
        strong
        selected={selected}
        open={frame.layers.length > 0 ? open : undefined}
        onToggle={() => setOpen((value) => !value)}
        onSelect={onSelectFrame}
      />
      {open ? (
        <LayerList
          layers={frame.layers}
          depth={1}
          selectedLayer={selectedLayer}
          onSelectLayer={onSelectLayer}
        />
      ) : null}
    </li>
  );
}

function LayerList({
  layers,
  depth,
  selectedLayer,
  onSelectLayer,
}: {
  layers: Layer[];
  depth: number;
  selectedLayer: string | null;
  onSelectLayer: (layerId: string) => void;
}) {
  if (layers.length === 0) return null;
  return (
    <ul role="group" className="flex flex-col">
      {layers.map((layer) => (
        <LayerRow
          key={layer.id}
          layer={layer}
          depth={depth}
          selectedLayer={selectedLayer}
          onSelectLayer={onSelectLayer}
        />
      ))}
    </ul>
  );
}

function LayerRow({
  layer,
  depth,
  selectedLayer,
  onSelectLayer,
}: {
  layer: Layer;
  depth: number;
  selectedLayer: string | null;
  onSelectLayer: (layerId: string) => void;
}) {
  // Groups start open near the top and closed deeper down, as a design tool does.
  const [open, setOpen] = useState(depth < 2);
  const selected = selectedLayer === layer.id;
  const inSelected =
    selectedLayer !== null && selectedLayer.startsWith(`${layer.id}.`);
  return (
    <li
      role="treeitem"
      aria-selected={selected}
      aria-expanded={layer.children.length > 0 ? open || inSelected : undefined}
    >
      <TreeRow
        depth={depth}
        icon={LAYER_ICONS[layer.kind]}
        label={layer.name}
        selected={selected}
        open={layer.children.length > 0 ? open || inSelected : undefined}
        onToggle={() => setOpen((value) => !value)}
        onSelect={() => onSelectLayer(layer.id)}
      />
      {open || inSelected ? (
        <LayerList
          layers={layer.children}
          depth={depth + 1}
          selectedLayer={selectedLayer}
          onSelectLayer={onSelectLayer}
        />
      ) : null}
    </li>
  );
}

function TreeRow({
  depth,
  icon: Icon,
  label,
  strong,
  selected,
  open,
  onToggle,
  onSelect,
}: {
  depth: number;
  icon: typeof Frame;
  label: string;
  strong?: boolean;
  selected: boolean;
  /** Undefined when the row has no children. */
  open?: boolean;
  onToggle: () => void;
  onSelect: () => void;
}) {
  const Caret = open ? ChevronDown : ChevronRight;
  return (
    <div
      className={cn(
        "flex h-7 items-center gap-1.75 rounded-control-sm pl-(--indent) pr-2 text-xs whitespace-nowrap text-foreground",
        selected ? "bg-signal/18" : "hover:bg-muted",
      )}
      style={{ "--indent": `${6 + depth * 14}px` } as CSSProperties}
    >
      {open === undefined ? (
        <span className="w-2.5 shrink-0" aria-hidden="true" />
      ) : (
        <button
          type="button"
          aria-label={open ? `Collapse ${label}` : `Expand ${label}`}
          className="-mr-[3px] grid size-2.5 shrink-0 place-items-center text-subtle-foreground"
          onClick={onToggle}
        >
          <Caret className="size-2.5" />
        </button>
      )}
      <button
        type="button"
        onClick={onSelect}
        className={cn(
          "flex min-w-0 flex-1 items-center gap-1.75 text-left outline-none focus-visible:underline",
          strong && "font-semibold",
        )}
      >
        <Icon
          className={cn(
            "size-[13px] shrink-0",
            selected ? "text-foreground" : "text-subtle-foreground",
          )}
          aria-hidden="true"
        />
        <span className="truncate">{label}</span>
      </button>
    </div>
  );
}

/** Registers an existing folder as a design file (operator only). */
export function RegisterFileForm({
  onSubmit,
  onCancel,
  pending,
}: {
  onSubmit: (input: { path: string; name?: string }) => void;
  onCancel?: () => void;
  pending: boolean;
}) {
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  return (
    <form
      aria-label="New design file"
      className="flex w-full flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (!path.trim()) return;
        onSubmit({ path: path.trim(), name: name.trim() || undefined });
      }}
    >
      <Input
        aria-label="Folder"
        placeholder="~/Designs/landing"
        value={path}
        onChange={(event) => setPath(event.target.value)}
      />
      <Input
        aria-label="Name"
        placeholder="Name (optional)"
        value={name}
        onChange={(event) => setName(event.target.value)}
      />
      <div className="flex justify-end gap-2">
        {onCancel ? (
          <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
            Cancel
          </Button>
        ) : null}
        <Button
          type="submit"
          variant="secondary"
          size="sm"
          disabled={pending || !path.trim()}
        >
          Add design file
        </Button>
      </div>
    </form>
  );
}
