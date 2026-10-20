import { Message, MessageContent } from "@/components/ui/message";
import { StreamingAnswer } from "../chat/StreamingAnswer";
import { AnswerVisual } from "./AnswerVisual";
import { ThinkingTrace } from "../chat/ThinkingTrace";
import { FailureBubble, UserTurn } from "../chat/TurnView";
import {
  answerSourceMs,
  answerWordMs,
  storyTimes,
  traceAt,
  traceStart,
  type ThinkingStory,
} from "./sampleTraces";

const noop = () => {};

/**
 * One recorded turn at `time` ms after the question was sent: the question,
 * the thinking steps, then the streamed answer or the failure. Nothing shows
 * before the question is sent. Change `replay` to start the animations over.
 */
export function StoryReplay({
  story,
  time,
  replay,
  onStop,
  layout,
  latest = true,
}: {
  story: ThinkingStory;
  time: number;
  replay: string;
  onStop?: () => void;
  /** "open" for a wide chat such as the Mac app or the web. */
  layout?: "card" | "open";
  /** Only the newest answer in a chat keeps follow-ups and actions. */
  latest?: boolean;
}) {
  if (time < 0) return null;
  const times = storyTimes(story);
  const done = time >= times.end;
  const sources = story.sources ?? [];
  return (
    <>
      <UserTurn message={story.question} />
      <Message>
        <MessageContent>
          <ThinkingTrace
            key={replay}
            trace={traceAt(story.spans, time, story.traceId)}
            now={traceStart + time}
            className={layout}
            thoughts={layout !== "open"}
          />
        </MessageContent>
      </Message>
      {story.failure && done && (
        <FailureBubble error={story.failure} onSendAgain={noop} />
      )}
      {story.answer && time >= story.end && (
        <Message>
          <MessageContent>
            <StreamingAnswer
              key={replay}
              answer={story.answer}
              sources={sources}
              sourcesShown={Math.min(
                sources.length,
                Math.floor((time - story.end) / answerSourceMs) + 1,
              )}
              shown={
                done
                  ? Infinity
                  : Math.floor((time - times.answerStart) / answerWordMs)
              }
              streaming={!done}
              elapsedMs={layout === "open" ? undefined : times.end}
              followUps={story.followUps}
              onFollowUp={noop}
              onSendAgain={noop}
              onStop={onStop}
              onFeedback={noop}
              layout={layout}
              actions={latest}
              visual={story.chart && <AnswerVisual chart={story.chart} />}
            />
          </MessageContent>
        </Message>
      )}
    </>
  );
}
