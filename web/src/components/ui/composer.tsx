import * as React from "react";
import { cn } from "cn";

import { QuietIcon } from "@/components/QuietIcon";
import {
  InputGroup,
  InputGroupButton,
  InputGroupTextarea,
} from "@/components/ui/input-group";
import { Spinner } from "@/components/ui/spinner";

/**
 * Design System Composer (docs/design.md §5.2): the message box shared by
 * chat and Spaces such as Build. A surface face in a hairline ring: single-row
 * by default with leading tools, text field, and trailing tools ending in a
 * circular send button, expanding to place the text above the toolbar when
 * multiline or showing footer items. Enter sends; Shift+Enter and IME
 * composition do not.
 */
function Composer({
  value,
  onValueChange,
  onSubmit,
  label,
  placeholder,
  sendLabel = "Send",
  sendTitle,
  sendVariant = "default",
  sending = false,
  canSubmit,
  rows = 1,
  submitOnEnter = true,
  leadingTools,
  trailingTools,
  tools,
  className,
  textareaProps,
  ref,
}: {
  value: string;
  onValueChange: (value: string) => void;
  onSubmit: () => void;
  /** The textarea's accessible name. */
  label: string;
  placeholder?: string;
  sendLabel?: string;
  /** The send button's hover hint, such as "Steer Dino at the next safe step". */
  sendTitle?: string;
  /** The send button's face; the inverse button by default. */
  sendVariant?: React.ComponentProps<typeof InputGroupButton>["variant"];
  /** Shows a spinner in the send button and blocks sending. */
  sending?: boolean;
  /** Defaults to "the trimmed value is not empty". */
  canSubmit?: boolean;
  rows?: number;
  submitOnEnter?: boolean;
  /** Controls sitting left of the input in single-row mode and left of the footer when expanded. */
  leadingTools?: React.ReactNode;
  /** Controls sitting just left of the send button on the trailing side. */
  trailingTools?: React.ReactNode;
  /** Footer pieces (chips, status, alerts) that place the composer in two-row mode when present. */
  tools?: React.ReactNode;
  className?: string;
  textareaProps?: Omit<
    React.ComponentProps<typeof InputGroupTextarea>,
    "value" | "onChange" | "rows" | "placeholder" | "aria-label"
  >;
  ref?: React.Ref<HTMLDivElement>;
}) {
  const {
    ref: externalTextareaRef,
    className: textareaClassName,
    onKeyDown: externalOnKeyDown,
    ...restTextareaProps
  } = textareaProps ?? {};
  const innerTextareaRef = React.useRef<HTMLTextAreaElement | null>(null);
  React.useImperativeHandle(
    externalTextareaRef,
    () => innerTextareaRef.current as HTMLTextAreaElement,
    [],
  );

  const hasLeading =
    leadingTools !== null &&
    leadingTools !== undefined &&
    leadingTools !== false;
  const hasFooter = tools !== null && tools !== undefined && tools !== false;
  const hasNewline = value.includes("\n");
  const [wrapped, setWrapped] = React.useState(false);
  const wrapTriggerLengthRef = React.useRef<number | null>(null);

  const expanded =
    rows > 1 || hasFooter || hasNewline || (value.length > 0 && wrapped);

  React.useLayoutEffect(() => {
    const frame = requestAnimationFrame(() => {
      if (value.length === 0) {
        wrapTriggerLengthRef.current = null;
        if (wrapped) setWrapped(false);
        return;
      }
      if (wrapped) {
        if (
          !hasNewline &&
          wrapTriggerLengthRef.current !== null &&
          value.length <= Math.max(0, wrapTriggerLengthRef.current - 12)
        ) {
          wrapTriggerLengthRef.current = null;
          setWrapped(false);
        }
        return;
      }
      if (rows > 1 || hasFooter || hasNewline) return;
      const el = innerTextareaRef.current;
      if (!el || el.scrollHeight <= 0) return;
      const style = getComputedStyle(el);
      const lineHeight = parseFloat(style.lineHeight);
      const paddingTop = parseFloat(style.paddingTop);
      const paddingBottom = parseFloat(style.paddingBottom);
      const singleLineHeight =
        Number.isFinite(lineHeight) &&
        Number.isFinite(paddingTop) &&
        Number.isFinite(paddingBottom)
          ? lineHeight + paddingTop + paddingBottom
          : 30;
      if (el.scrollHeight > singleLineHeight + 8) {
        wrapTriggerLengthRef.current = value.length;
        setWrapped(true);
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [value, hasNewline, wrapped, rows, hasFooter]);

  const ready = (canSubmit ?? value.trim().length > 0) && !sending;
  const submit = () => {
    if (ready) onSubmit();
  };

  return (
    <InputGroup
      ref={ref}
      variant="composer"
      data-multiline={expanded ? "true" : "false"}
      className={cn(
        "grid gap-x-1.5",
        expanded
          ? "grid-cols-[minmax(0,1fr)_auto] items-end gap-y-1.5"
          : hasLeading
            ? "grid-cols-[auto_minmax(0,1fr)_auto] items-center"
            : "grid-cols-[minmax(0,1fr)_auto] items-center",
        className,
      )}
      onClick={(event) => {
        const target = event.target as HTMLElement | null;
        if (
          target?.closest("button, a, input, select, textarea, [role='button']")
        ) {
          return;
        }
        innerTextareaRef.current?.focus();
      }}
    >
      <InputGroupTextarea
        {...restTextareaProps}
        ref={innerTextareaRef}
        aria-label={label}
        placeholder={placeholder}
        value={value}
        rows={rows}
        className={cn(
          expanded
            ? "col-span-full row-start-1"
            : hasLeading
              ? "col-start-2 row-start-1"
              : "col-start-1 row-start-1",
          textareaClassName,
        )}
        onChange={(event) => onValueChange(event.target.value)}
        onKeyDown={(event) => {
          externalOnKeyDown?.(event);
          if (
            !event.defaultPrevented &&
            submitOnEnter &&
            event.key === "Enter" &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            submit();
          }
        }}
      />
      <div
        data-slot="composer-leading"
        className={cn(
          expanded
            ? hasLeading || hasFooter
              ? "col-start-1 row-start-2 flex min-w-0 flex-wrap items-center gap-1"
              : "hidden"
            : hasLeading
              ? "col-start-1 row-start-1 flex items-center gap-1"
              : "hidden",
        )}
      >
        {leadingTools}
        {tools}
      </div>
      <div
        data-slot="composer-trailing"
        className={cn(
          "flex shrink-0 items-center gap-1.5",
          expanded
            ? "col-start-2 row-start-2 self-end"
            : hasLeading
              ? "col-start-3 row-start-1"
              : "col-start-2 row-start-1",
        )}
      >
        {trailingTools}
        <InputGroupButton
          variant={sendVariant}
          size="icon-sm"
          className="rounded-full"
          aria-label={sendLabel}
          title={sendTitle}
          disabled={!ready}
          onClick={submit}
        >
          {sending ? <Spinner /> : <QuietIcon name="up" />}
        </InputGroupButton>
      </div>
    </InputGroup>
  );
}

export { Composer };
