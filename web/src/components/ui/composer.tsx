import * as React from "react";

import { QuietIcon } from "@/components/QuietIcon";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupTextarea,
} from "@/components/ui/input-group";
import { Spinner } from "@/components/ui/spinner";

/**
 * Design System Composer (docs/design.md §5.2): the message box shared by
 * chat and Spaces such as Build. A surface face in a hairline ring, a
 * textarea, and a footer with the caller's tools on the left and the send
 * button on the right. Enter sends; Shift+Enter and IME composition do not.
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
  /** Footer pieces left of the send button: attach, hand off, a hint. */
  tools?: React.ReactNode;
  className?: string;
  textareaProps?: Omit<
    React.ComponentProps<typeof InputGroupTextarea>,
    "value" | "onChange" | "rows" | "placeholder" | "aria-label"
  >;
  ref?: React.Ref<HTMLDivElement>;
}) {
  const ready = (canSubmit ?? value.trim().length > 0) && !sending;
  const submit = () => {
    if (ready) onSubmit();
  };
  return (
    <InputGroup ref={ref} variant="composer" className={className}>
      <InputGroupTextarea
        {...textareaProps}
        aria-label={label}
        placeholder={placeholder}
        value={value}
        rows={rows}
        onChange={(event) => onValueChange(event.target.value)}
        onKeyDown={(event) => {
          textareaProps?.onKeyDown?.(event);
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
      <InputGroupAddon align="block-end">
        {tools}
        <InputGroupButton
          variant={sendVariant}
          size="icon-sm"
          className="ml-auto"
          aria-label={sendLabel}
          title={sendTitle}
          disabled={!ready}
          onClick={submit}
        >
          {sending ? <Spinner /> : <QuietIcon name="up" />}
        </InputGroupButton>
      </InputGroupAddon>
    </InputGroup>
  );
}

export { Composer };
