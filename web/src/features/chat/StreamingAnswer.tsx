import {
  Fragment,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  ArrowRight,
  RotateCw,
  Square,
  ThumbsDown,
  ThumbsUp,
} from "lucide-react";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { parseAnswer, type AnswerToken } from "./answerText";
import { CopyButton } from "./TurnView";
import "./StreamingAnswer.css";

export type AnswerSource = {
  /** Short label on citation chips, such as a file name. */
  name: string;
  title: string;
  detail?: string;
  /** Defaults to a file. */
  icon?: QuietIconName;
};

const feedbackReasons = [
  "Not accurate",
  "Wrong source",
  "Too long",
  "Out of date",
];

/** Follows the content's height so the card glides as lines are added. */
function useGlideHeight() {
  const ref = useRef<HTMLDivElement>(null);
  const [value, setValue] = useState<number>();
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() =>
      setValue(element.getBoundingClientRect().height),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, value] as const;
}

/**
 * An answer with the sources it came from: source cards pop in, words fade
 * in out of a light blur, citation chips point back at their card, and a
 * pulsing dot marks where the text grows. `shown` counts revealed words and
 * citations (see answerLength); omit it to show everything.
 */
export function StreamingAnswer({
  answer,
  sources,
  sourcesShown = sources.length,
  shown = Infinity,
  streaming,
  elapsedMs,
  followUps = [],
  onFollowUp,
  onSendAgain,
  onStop,
  onFeedback,
  layout = "card",
  visual,
  actions = true,
}: {
  answer: string;
  sources: AnswerSource[];
  sourcesShown?: number;
  shown?: number;
  streaming: boolean;
  elapsedMs?: number;
  followUps?: string[];
  onFollowUp?: (question: string) => void;
  onSendAgain?: () => void;
  onStop?: () => void;
  onFeedback?: (value: "up" | "down", reason?: string) => void;
  /**
   * "card" boxes the answer for a narrow column; "open" drops the box and
   * the source cards so a wide chat shows more at once.
   */
  layout?: "card" | "open";
  /** A chart or table shown under the text once it is written. */
  visual?: ReactNode;
  /** Follow-ups, copy and feedback; older turns in a chat leave them out. */
  actions?: boolean;
}) {
  const [lit, setLit] = useState<number | null>(null);
  const [innerRef, height] = useGlideHeight();
  const [feedback, setFeedback] = useState<"up" | "down" | null>(null);
  const [reason, setReason] = useState<string | null>(null);
  const reading = sourcesShown < sources.length;
  const writing = streaming && !reading;
  const blocks = parseAnswer(answer);
  const limit = reading ? 0 : shown;
  // Number every word and citation in reading order, so `shown` can cut
  // the answer anywhere and the cursor sits right after the last one.
  const starts: number[][] = [];
  let total = 0;
  for (const block of blocks) {
    const row: number[] = [];
    for (const tokens of block.items) {
      row.push(total);
      total += tokens.filter((token) => token.kind !== "space").length;
    }
    starts.push(row);
  }
  const lastShown = Math.min(limit, total) - 1;
  const cursor = <span className="answer-cursor" aria-hidden="true" />;

  const renderTokens = (tokens: AnswerToken[], start: number) => {
    const nodes: ReactNode[] = [];
    let order = start;
    tokens.forEach((token, index) => {
      if (order >= limit) return;
      if (token.kind === "space") {
        nodes.push(" ");
        return;
      }
      const current = order;
      order += 1;
      if (token.kind === "word") {
        const word = (
          <span key={index} className="answer-word">
            {token.text}
          </span>
        );
        nodes.push(
          token.code ? (
            <code key={index}>{word}</code>
          ) : token.bold ? (
            <strong key={index}>{word}</strong>
          ) : (
            word
          ),
        );
      } else {
        const cited = token.sources.filter((id) => sources[id]);
        const first = sources[cited[0] ?? -1];
        // Keep a citation on the line of the word it backs.
        const backed =
          first && tokens[index - 2]?.kind === "word" ? nodes.splice(-2) : [];
        if (first)
          nodes.push(
            <span key={index} className="answer-cite-run">
              {backed}
              <Tooltip>
                <TooltipTrigger
                  render={
                    <button
                      type="button"
                      className={cn(
                        "answer-cite",
                        lit != null && cited.includes(lit) && "lit",
                      )}
                      aria-label={`Source: ${cited.map((id) => sources[id]!.title).join(", ")}`}
                      onMouseEnter={() => setLit(cited[0]!)}
                      onMouseLeave={() => setLit(null)}
                      onFocus={() => setLit(cited[0]!)}
                      onBlur={() => setLit(null)}
                    />
                  }
                >
                  {first.name}
                  {cited.length > 1 && <span>+{cited.length - 1}</span>}
                </TooltipTrigger>
                <TooltipContent className="answer-preview">
                  {cited.map((id) => (
                    <span key={id}>
                      <b>{sources[id]!.title}</b>
                      {sources[id]!.detail && <i>{sources[id]!.detail}</i>}
                    </span>
                  ))}
                </TooltipContent>
              </Tooltip>
            </span>,
          );
      }
      if (writing && current === lastShown && limit < total)
        nodes.push(<Fragment key="cursor">{cursor}</Fragment>);
    });
    return nodes;
  };

  const copyText = [
    blocks
      .map((block) =>
        block.items
          .map(
            (tokens) =>
              (block.list ? "- " : "") +
              tokens
                .map((token) =>
                  token.kind === "space"
                    ? " "
                    : token.kind === "word"
                      ? token.text
                      : token.sources.map((id) => `[${id + 1}]`).join(""),
                )
                .join(""),
          )
          .join("\n"),
      )
      .join("\n\n"),
    sources.map((source, index) => `[${index + 1}] ${source.title}`).join("\n"),
  ].join("\n\n");

  return (
    <section
      className={cn("streaming-answer", layout)}
      aria-label="RushDino's answer"
      style={{ height }}
    >
      <div ref={innerRef} className="answer-inner">
        {/* A wide chat keeps sources in the citation chips: it shows only
            "Reading N sources" while it reads, and no source cards. */}
        {sources.length > 0 && (layout === "card" || reading) && (
          <p className={cn("answer-label", reading && "thinking-shimmer")}>
            <QuietIcon name="folder" size={13} />
            {reading
              ? `Reading ${sources.length} sources`
              : `${sources.length} sources`}
          </p>
        )}
        {sources.length > 0 && layout === "card" && (
          <ol className="answer-sources">
            {sources.slice(0, sourcesShown).map((source, index) => (
              <li
                key={source.title}
                className={cn("answer-source", lit === index && "lit")}
                title={source.detail}
                onMouseEnter={() => setLit(index)}
                onMouseLeave={() => setLit(null)}
              >
                <span className="answer-source-name">
                  <QuietIcon name={source.icon ?? "folder"} size={11} />
                  <span className="answer-source-label">{source.name}</span>
                  <span className="answer-source-index">{index + 1}</span>
                </span>
                <span className="answer-source-title">{source.title}</span>
              </li>
            ))}
          </ol>
        )}
        {!reading && (
          <div className="answer-body" aria-busy={streaming}>
            {blocks.map((block, index) => {
              const row = starts[index] ?? [];
              if ((row[0] ?? 0) >= limit) return null;
              return block.list ? (
                <ul key={index}>
                  {block.items.map((tokens, item) =>
                    (row[item] ?? 0) >= limit ? null : (
                      <li key={item}>{renderTokens(tokens, row[item] ?? 0)}</li>
                    ),
                  )}
                </ul>
              ) : (
                <p key={index}>
                  {renderTokens(block.items[0] ?? [], row[0] ?? 0)}
                </p>
              );
            })}
            {writing && limit >= total && cursor}
          </div>
        )}
        {visual && !reading && limit >= total && (
          <div className="answer-visual">{visual}</div>
        )}
        {streaming && onStop && (
          <div className="answer-actions">
            <Button variant="outline" size="sm" onClick={onStop}>
              <Square data-icon="inline-start" />
              Stop
            </Button>
          </div>
        )}
        {!streaming && actions && (
          <>
            {followUps.length > 0 && (
              <div className="answer-follow-ups">
                <p>Related</p>
                {followUps.map((question) => (
                  <button
                    key={question}
                    type="button"
                    onClick={() => onFollowUp?.(question)}
                  >
                    {question}
                    <ArrowRight size={13} aria-hidden="true" />
                  </button>
                ))}
              </div>
            )}
            <div className="answer-actions">
              <CopyButton content={copyText} />
              {onSendAgain && (
                <Button
                  variant="ghost"
                  size="icon-xs"
                  onClick={onSendAgain}
                  aria-label="Send again"
                  title="Send again (adds a new turn)"
                >
                  <RotateCw />
                </Button>
              )}
              {onFeedback && (
                <>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    aria-label="Good answer"
                    aria-pressed={feedback === "up"}
                    onClick={() => {
                      setFeedback("up");
                      setReason(null);
                      onFeedback("up");
                    }}
                  >
                    <ThumbsUp />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    aria-label="Bad answer"
                    aria-pressed={feedback === "down"}
                    onClick={() => setFeedback("down")}
                  >
                    <ThumbsDown />
                  </Button>
                </>
              )}
              {elapsedMs != null && (
                <span className="answer-elapsed">
                  Answered in {(elapsedMs / 1000).toFixed(1)}s
                </span>
              )}
            </div>
            {feedback === "down" && !reason && (
              <div className="answer-reasons" aria-label="What went wrong?">
                {feedbackReasons.map((item) => (
                  <button
                    key={item}
                    type="button"
                    onClick={() => {
                      setReason(item);
                      onFeedback?.("down", item);
                    }}
                  >
                    {item}
                  </button>
                ))}
              </div>
            )}
            <p className="answer-thanks" aria-live="polite">
              {feedback === "up" || reason ? "Thanks for the feedback" : ""}
            </p>
          </>
        )}
      </div>
    </section>
  );
}
