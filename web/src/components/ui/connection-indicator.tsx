import { CircleCheck, LoaderCircle } from "lucide-react";
import "./connection-indicator.css";

/** Newly verified connections acknowledge success before settling to an icon. */
export function ConnectionIndicator({
  checking,
  fresh,
  title,
}: {
  checking: boolean;
  fresh: boolean;
  title?: string;
}) {
  return (
    <span
      role="status"
      aria-label={checking ? "Checking connection" : "Connected"}
      title={title}
    >
      {checking ? (
        <LoaderCircle
          size={16}
          strokeWidth={1.5}
          className="animate-spin text-muted-foreground motion-reduce:animate-none"
          aria-hidden="true"
        />
      ) : (
        <span
          className="connection-indicator"
          data-fresh={fresh}
          aria-hidden="true"
        >
          <span className="connection-indicator-surface" />
          <span className="connection-indicator-icon">
            <CircleCheck size={16} strokeWidth={2} absoluteStrokeWidth />
          </span>
          <span className="connection-indicator-label">
            <span>Connected</span>
          </span>
        </span>
      )}
    </span>
  );
}
