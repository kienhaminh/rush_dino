import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  CheckSquare,
  Heading2,
  Lightbulb,
  Plus,
  Table2,
  Text,
  Trash2,
  type LucideIcon,
} from "lucide-react";
import { cn } from "cn";
import { Checkbox } from "@/components/ui/checkbox";
import { AutoTextarea } from "./AutoTextarea";
import type { Block, BlockType } from "./api";
import { convertBlock, newBlock, slashMatches } from "./officeModel";
import { TableBlockView } from "./TableBlockView";

const SLASH_ICONS: Record<BlockType, LucideIcon> = {
  paragraph: Text,
  heading: Heading2,
  todo: CheckSquare,
  callout: Lightbulb,
  table: Table2,
};

const TEXT_CLASS: Record<Exclude<BlockType, "table">, string> = {
  paragraph: "text-lg leading-6.75",
  heading: "mt-3 text-xl leading-7 font-semibold",
  todo: "text-lg leading-6.75",
  callout: "text-lg leading-[25px]",
};

const PLACEHOLDER: Record<Exclude<BlockType, "table">, string> = {
  paragraph: "Type '/' for blocks",
  heading: "Heading",
  todo: "To-do",
  callout: "Callout",
};

/** The page body: blocks edited in place, with the `/` block menu. */
export function BlockList({
  blocks,
  onChange,
}: {
  blocks: Block[];
  onChange: (next: Block[]) => void;
}) {
  const refs = useRef(new Map<string, HTMLTextAreaElement>());
  // The block to focus after the next render, set by the edits below.
  const pendingFocus = useRef<{ id: string; atEnd: boolean } | null>(null);
  const setFocusId = (target: { id: string; atEnd: boolean }) => {
    pendingFocus.current = target;
  };
  const [menu, setMenu] = useState<{ id: string; index: number } | null>(null);

  useEffect(() => {
    const focusId = pendingFocus.current;
    if (!focusId) return;
    pendingFocus.current = null;
    const el = refs.current.get(focusId.id);
    if (el) {
      el.focus();
      const at = focusId.atEnd ? el.value.length : 0;
      el.setSelectionRange(at, at);
    }
  });

  const replace = (id: string, next: Block) =>
    onChange(blocks.map((block) => (block.id === id ? next : block)));

  const insertAfter = (id: string | null, block: Block) => {
    const index = id ? blocks.findIndex((b) => b.id === id) : blocks.length - 1;
    const next = [...blocks];
    next.splice(index + 1, 0, block);
    onChange(next);
    if (block.type !== "table") setFocusId({ id: block.id, atEnd: false });
  };

  const remove = (id: string) => {
    const index = blocks.findIndex((b) => b.id === id);
    const before = blocks
      .slice(0, index)
      .reverse()
      .find((b) => b.type !== "table");
    onChange(blocks.filter((b) => b.id !== id));
    if (before) setFocusId({ id: before.id, atEnd: true });
  };

  const choose = (block: Block, type: BlockType) => {
    setMenu(null);
    const next = convertBlock({ ...block, text: "" }, type);
    if (type === "table") {
      // A table cannot take the caret, so a text block follows it.
      const index = blocks.findIndex((b) => b.id === block.id);
      const after = newBlock();
      const list = [...blocks];
      list.splice(index, 1, next, after);
      onChange(list);
      setFocusId({ id: after.id, atEnd: false });
      return;
    }
    replace(block.id, next);
    setFocusId({ id: block.id, atEnd: true });
  };

  const onKeyDown = (
    event: KeyboardEvent<HTMLTextAreaElement>,
    block: Block,
  ) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    const options = slashMatches(block.text);
    if (options && menu?.id === block.id && options.length) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const step = event.key === "ArrowDown" ? 1 : -1;
        setMenu({
          id: block.id,
          index: (menu.index + step + options.length) % options.length,
        });
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        const picked = options[Math.min(menu.index, options.length - 1)];
        if (picked) choose(block, picked.type);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setMenu(null);
        return;
      }
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      // Enter in an empty to-do, heading or callout ends it: the block turns back into text.
      if (block.text === "" && block.type !== "paragraph") {
        replace(block.id, convertBlock(block, "paragraph"));
        setFocusId({ id: block.id, atEnd: true });
        return;
      }
      const el = event.currentTarget;
      const head = block.text.slice(0, el.selectionStart);
      const tail = block.text.slice(el.selectionEnd);
      // A to-do continues as a to-do; anything else continues as text.
      const nextType = block.type === "todo" ? "todo" : "paragraph";
      const created = newBlock(nextType, tail);
      const index = blocks.findIndex((b) => b.id === block.id);
      const list = [...blocks];
      list.splice(index, 1, { ...block, text: head }, created);
      onChange(list);
      setFocusId({ id: created.id, atEnd: false });
      return;
    }
    if (event.key === "Backspace" && block.text === "") {
      event.preventDefault();
      if (block.type !== "paragraph") {
        // The text moves out of the to-do or callout frame, so it is focused again.
        replace(block.id, convertBlock(block, "paragraph"));
        setFocusId({ id: block.id, atEnd: true });
        return;
      }
      if (blocks.length > 1) remove(block.id);
    }
  };

  if (!blocks.length) {
    return (
      <button
        type="button"
        onClick={() => insertAfter(null, newBlock())}
        className="w-full py-1 text-left text-lg leading-6.75 text-subtle-foreground"
      >
        Click to start writing, or type '/' for blocks
      </button>
    );
  }

  return (
    <div className="flex flex-col">
      {blocks.map((block) => {
        if (block.type === "table" && block.table) {
          const table = block.table;
          return (
            <div key={block.id} className="group/block relative">
              <BlockGutter
                onRemove={() => remove(block.id)}
                onAdd={() => insertAfter(block.id, newBlock())}
              />
              <TableBlockView
                table={table}
                onChange={(next) =>
                  replace(block.id, { ...block, table: next })
                }
              />
            </div>
          );
        }
        const kind = block.type === "table" ? "paragraph" : block.type;
        const options = slashMatches(block.text);
        const menuOpen = Boolean(
          options && options.length && menu?.id === block.id,
        );
        const text = (
          <AutoTextarea
            ref={(el) => {
              if (el) refs.current.set(block.id, el);
              else refs.current.delete(block.id);
            }}
            aria-label={
              kind === "heading"
                ? "Heading"
                : kind === "todo"
                  ? "To-do"
                  : "Text"
            }
            value={block.text}
            placeholder={PLACEHOLDER[kind]}
            onChange={(event) => {
              const value = event.target.value;
              replace(block.id, { ...block, text: value });
              setMenu(slashMatches(value) ? { id: block.id, index: 0 } : null);
            }}
            onKeyDown={(event) => onKeyDown(event, block)}
            onBlur={() =>
              setMenu((current) => (current?.id === block.id ? null : current))
            }
            aria-expanded={menuOpen || undefined}
            aria-controls={menuOpen ? `slash-${block.id}` : undefined}
            className={cn(
              TEXT_CLASS[kind],
              "py-0.5 text-foreground",
              kind === "todo" &&
                block.checked &&
                "text-subtle-foreground line-through",
            )}
          />
        );
        return (
          <div key={block.id} className="group/block relative">
            <BlockGutter
              onRemove={() => remove(block.id)}
              onAdd={() => insertAfter(block.id, newBlock())}
            />
            {kind === "todo" ? (
              <div className="flex items-start gap-2.5">
                <Checkbox
                  aria-label={block.checked ? "Mark not done" : "Mark done"}
                  checked={Boolean(block.checked)}
                  onCheckedChange={(checked) =>
                    replace(block.id, { ...block, checked: Boolean(checked) })
                  }
                  className="mt-[7.5px]"
                />
                {text}
              </div>
            ) : kind === "callout" ? (
              <div className="my-2 flex gap-3 rounded-md bg-item px-3.5 py-2.5">
                <Lightbulb
                  className="mt-0.5 size-[18px] shrink-0 text-attention"
                  aria-hidden="true"
                />
                {text}
              </div>
            ) : (
              text
            )}
            {menuOpen && options ? (
              <div
                id={`slash-${block.id}`}
                role="listbox"
                aria-label="Insert block"
                className="absolute top-8 left-0 z-10 w-[260px] rounded-lg bg-popover p-1.5 text-popover-foreground shadow-float"
              >
                <div className="px-2 pt-1.5 pb-1 text-xs text-subtle-foreground">
                  Basic blocks
                </div>
                {options.map((option, index) => {
                  const Icon = SLASH_ICONS[option.type];
                  return (
                    <div
                      key={option.type}
                      role="option"
                      aria-selected={index === menu?.index}
                      onMouseDown={(event) => {
                        event.preventDefault();
                        choose(block, option.type);
                      }}
                      onMouseEnter={() => setMenu({ id: block.id, index })}
                      className={cn(
                        "flex h-10 cursor-pointer items-center gap-2.5 rounded-control-sm px-2 text-sm",
                        index === menu?.index && "bg-muted",
                      )}
                    >
                      <span className="grid size-7 shrink-0 place-items-center rounded-control-sm bg-background ring-1 ring-hair">
                        <Icon
                          className="size-4 text-muted-foreground"
                          aria-hidden="true"
                        />
                      </span>
                      <div>
                        {option.label}
                        <small className="block text-xs leading-3.5 text-subtle-foreground">
                          {option.hint}
                        </small>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

/** The hover controls left of a block: add below, remove. */
function BlockGutter({
  onAdd,
  onRemove,
}: {
  onAdd: () => void;
  onRemove: () => void;
}) {
  return (
    <div className="absolute top-1 -left-12 flex gap-0.5 text-subtle-foreground opacity-0 group-hover/block:opacity-100 group-focus-within/block:opacity-100">
      <button
        type="button"
        aria-label="Add a block below"
        onClick={onAdd}
        className="grid h-[22px] w-5 place-items-center rounded-sm hover:bg-muted"
      >
        <Plus className="size-3.5" />
      </button>
      <button
        type="button"
        aria-label="Delete block"
        onClick={onRemove}
        className="grid h-[22px] w-5 place-items-center rounded-sm hover:bg-muted"
      >
        <Trash2 className="size-3.5" />
      </button>
    </div>
  );
}
