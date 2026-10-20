import { channels } from "./channelScript";
import {
  desktopSent,
  desktopStory,
  drafts,
  sessionLanes,
  telegramChats,
  webSent,
  webStory,
} from "./conversationScript";
import { storyTimes, traceStart, type ThinkingStory } from "./sampleTraces";
import type { Span } from "../chat/MessageTrace";

const starts = (spans: Span[], from: number) =>
  spans.map((span) => from + Date.parse(span.startedAt) - traceStart);

/** When each step of a story starts, and when its answer starts and ends. */
export const storyMarks = (story: ThinkingStory, sent = 0) => {
  const times = storyTimes(story);
  return [
    ...starts(story.spans, sent),
    sent + times.answerStart,
    sent + times.end,
  ];
};

/**
 * Every moment something changes on the scenario page: a draft starts, a
 * message lands, a step starts, an answer starts or finishes, a session
 * changes state. The timeline's step buttons pause on each.
 */
export const scenarioMarks = [
  ...new Set(
    [
      ...drafts.flatMap((draft) => [draft.from, draft.to]),
      ...storyMarks(desktopStory, desktopSent),
      ...storyMarks(webStory, webSent),
      ...[telegramChats.direct, telegramChats.group].flatMap((chat) =>
        chat.messages.flatMap((message) =>
          message.reaction == null
            ? [message.at]
            : [message.at, message.reaction],
        ),
      ),
      ...sessionLanes.flatMap((lane) =>
        lane.segments.flatMap((segment) => [segment.from, segment.to]),
      ),
      ...Object.values(channels).flatMap((channel) =>
        channel.items.flatMap((item) =>
          item.kind === "run"
            ? starts(item.run.spans, item.run.start)
            : [item.at],
        ),
      ),
    ].map(Math.round),
  ),
].sort((a, b) => a - b);
