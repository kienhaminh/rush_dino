import * as React from "react";
import { NumericFormat, type NumericFormatProps } from "react-number-format";
import { cn } from "cn";
import { Input } from "./input";

export type NumberInputProps = Omit<
  NumericFormatProps<React.ComponentProps<typeof Input>>,
  "customInput" | "type"
>;

/**
 * Formatted numeric input built on `react-number-format` and the shared `Input`
 * skin, avoiding native browser `type="number"` spinner controls.
 */
function NumberInput({
  className,
  decimalScale,
  inputMode,
  onValueChange,
  ...props
}: NumberInputProps) {
  return (
    <NumericFormat
      customInput={Input}
      type="text"
      inputMode={inputMode ?? (decimalScale === 0 ? "numeric" : "decimal")}
      decimalScale={decimalScale}
      className={cn("tabular-nums", className)}
      {...props}
      onValueChange={(values, sourceInfo) => {
        if (String(sourceInfo.source) !== "event") return;
        onValueChange?.(values, sourceInfo);
      }}
    />
  );
}

export { NumberInput };
