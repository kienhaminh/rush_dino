import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { RefreshCw } from "lucide-react";
import { AsyncContent } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "@/components/ui/select";
import {
  Table,
  TableHeader,
  TableHead,
  TableBody,
  TableRow,
  TableCell,
} from "@/components/ui/table";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { MetricChart } from "../metrics/MetricChart";
import {
  color,
  dateTime,
  duration,
  label,
  money,
  number,
} from "../metrics/format";
import { channelsApi } from "./api";
import type { TelegramMetrics, TelegramTotals } from "./api";
import "../metrics/metrics.css";

const count = (n: number | undefined) =>
  n == null ? "Unavailable" : number(n);
const cost = (n: number | null | undefined) =>
  n == null ? "Unavailable" : money(n);
const elapsed = (n: number | null | undefined) =>
  n == null ? "Unavailable" : duration(n);
function Values({ items }: { items: [string, string][] }) {
  return (
    <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3">
      {items.map(([name, value]) => (
        <div key={name} className="min-w-0">
          <dt className="text-xs text-muted-foreground">{name}</dt>
          <dd className="mt-1 wrap-break-word text-sm font-semibold">
            {value}
          </dd>
        </div>
      ))}
    </dl>
  );
}
function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="flex flex-col gap-4">
      <h3 className="text-base font-semibold">{title}</h3>
      {children}
    </section>
  );
}
export function ChannelMetrics() {
  const [range, setRange] = useState("7d");
  const [selected, setSelected] = useState("all");
  const client = useQueryClient();
  const overview = useQuery({
    queryKey: ["channels", "telegram", "metrics", range],
    queryFn: ({ signal }) => channelsApi.metrics(range, signal),
    refetchInterval: 30000,
  });
  const filtered = useQuery({
    queryKey: ["channels", "telegram", "metrics", range, selected],
    queryFn: ({ signal }) => channelsApi.metrics(range, signal, selected),
    enabled: selected !== "all",
    refetchInterval: 30000,
  });
  const query = selected === "all" ? overview : filtered;
  const options = [
    { value: "all", label: "All conversations" },
    ...(overview.data?.conversations ?? []).map((c) => ({
      value: c.id,
      label: c.title,
    })),
  ];
  return (
    <Card>
      <CardHeader>
        <CardTitle>Telegram activity</CardTitle>
        <CardDescription>
          Recorded messages, delivery, model usage and connection history.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-6">
          <div className="flex flex-wrap items-center gap-3">
            <ToggleGroup
              aria-label="Telegram activity period"
              value={[range]}
              onValueChange={(values) => {
                if (values[0]) setRange(values[0]);
              }}
            >
              <ToggleGroupItem value="24h">24 hours</ToggleGroupItem>
              <ToggleGroupItem value="7d">7 days</ToggleGroupItem>
              <ToggleGroupItem value="30d">30 days</ToggleGroupItem>
            </ToggleGroup>
            <Select
              items={options}
              value={selected}
              onValueChange={(value) => {
                if (value) setSelected(value);
              }}
            >
              <SelectTrigger
                aria-label="Telegram conversation filter"
                className="w-[220px] max-w-full"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {options.map((o) => (
                  <SelectItem key={o.value} value={o.value}>
                    {o.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant="ghost"
              size="icon"
              aria-label="Refresh Telegram metrics"
              disabled={query.isFetching}
              onClick={() =>
                void client.invalidateQueries({
                  queryKey: ["channels", "telegram", "metrics"],
                })
              }
            >
              <RefreshCw />
            </Button>
          </div>
          <AsyncContent
            pending={query.isPending}
            error={query.error}
            retry={query.refetch}
          >
            {query.data && <MetricDetails data={query.data} />}
          </AsyncContent>
        </div>
      </CardContent>
    </Card>
  );
}
function MetricDetails({ data }: { data: TelegramMetrics }) {
  const t = data.totals;
  const connection = data.connection;
  const timeline = data.timeline ?? [];
  const models = data.models ?? [];
  const conversations = data.conversations ?? [];
  const buckets = timeline.map((b) =>
    data.bucketUnit === "hour" ? b.bucket.slice(11, 16) : b.bucket.slice(5, 10),
  );
  const traffic = timeline.some((b) => b.receivedMessages > 0 || b.replies > 0);
  const usage = timeline.some((b) => b.totalTokens > 0);
  return (
    <div className="flex flex-col gap-6">
      <Values
        items={[
          ["Messages received", count(t.receivedMessages)],
          ["Replies", count(t.replies)],
          ["Active conversations", count(t.activeConversations)],
          ["Active participants", count(t.activeParticipants)],
          ["LLM calls", count(t.llmCalls)],
          ["Tokens", count(t.promptTokens + t.completionTokens)],
          ["Estimated cost", cost(t.estimatedCostUsd)],
          ["Average response", elapsed(t.avgResponseMs)],
          ["95% of replies within", elapsed(t.p95ResponseMs)],
        ]}
      />
      {connection && (
        <Section title="Connection history">
          <Values
            items={[
              ["Connection", label(connection.state)],
              [
                "Bot",
                connection.botUsername
                  ? `@${connection.botUsername}`
                  : "Not recorded",
              ],
              ["Disconnects in selected period", count(connection.disconnects)],
              [
                "First connected",
                dateTime(connection.firstConnectedAt ?? null),
              ],
              ["Last connected", dateTime(connection.lastConnectedAt ?? null)],
              ["Last message received", dateTime(connection.lastReceivedAt)],
              ["Last reply sent", dateTime(connection.lastSentAt)],
            ]}
          />
          {connection.lastError && (
            <p role="alert" className="text-sm text-destructive">
              {connection.lastError}
            </p>
          )}
          {(connection.history?.length ?? 0) > 0 && (
            <Accordion>
              <AccordionItem value="events">
                <AccordionTrigger>
                  Recent connection events ({connection.history!.length})
                </AccordionTrigger>
                <AccordionContent>
                  <ol className="flex flex-col gap-3">
                    {connection.history!.map((event, i) => (
                      <li
                        key={`${event.createdAt}-${i}`}
                        className="flex flex-col gap-1"
                      >
                        <span className="text-sm">
                          {label(event.state)}
                          {event.botUsername ? ` · @${event.botUsername}` : ""}
                        </span>
                        <time
                          className="text-xs text-muted-foreground"
                          dateTime={event.createdAt}
                        >
                          {dateTime(event.createdAt)}
                        </time>
                        {event.message && (
                          <p className="text-xs text-muted-foreground">
                            {event.message}
                          </p>
                        )}
                      </li>
                    ))}
                  </ol>
                </AccordionContent>
              </AccordionItem>
            </Accordion>
          )}
          <p className="text-xs text-muted-foreground">
            Connection dates and recent events include retained history outside
            the selected activity period.
          </p>
        </Section>
      )}
      {traffic && (
        <Section title="Messages and replies">
          <MetricChart
            label="Telegram messages and replies"
            labels={buckets}
            series={[
              {
                name: "Received",
                values: timeline.map((b) => b.receivedMessages),
                color: color(2),
              },
              {
                name: "Replies",
                values: timeline.map((b) => b.replies),
                color: color(1),
              },
            ]}
          />
        </Section>
      )}
      {usage && (
        <Section title="Tokens over time">
          <MetricChart
            label="Telegram tokens over time"
            labels={buckets}
            series={[
              {
                name: "Tokens",
                values: timeline.map((b) => b.totalTokens),
                color: color(1),
              },
            ]}
          />
        </Section>
      )}
      {timeline.some((bucket) => (bucket.estimatedCostUsd ?? 0) > 0) && (
        <Section title="Estimated cost over time (USD)">
          <MetricChart
            label="Telegram estimated cost over time"
            labels={buckets}
            series={[
              {
                name: "Estimated cost (USD)",
                values: timeline.map((bucket) => bucket.estimatedCostUsd),
                color: color(3),
              },
            ]}
          />
        </Section>
      )}
      <Section title="Delivery and attention">
        <Values items={delivery(t)} />
        {t.unconfirmedReplies > 0 && (
          <p className="text-sm text-muted-foreground">
            Automatic resend is stopped for unconfirmed replies to avoid
            duplicate messages. Check Telegram or read the reply in RushDino.
          </p>
        )}
      </Section>
      <Section title="Response timing">
        <Values
          items={[
            ["Waiting to start", elapsed(t.avgQueueMs)],
            ["Processing", elapsed(t.avgProcessingMs)],
            ["Sending", elapsed(t.avgDeliveryMs)],
          ]}
        />
        <p className="text-xs text-muted-foreground">
          Older replies may not have recorded timing data.
        </p>
      </Section>
      <Section title="Recorded model usage">
        <Values
          items={[
            ["Input tokens", count(t.promptTokens)],
            ["Output tokens", count(t.completionTokens)],
            ["Cached input tokens", count(t.cacheReadTokens)],
            ["Calls without pricing", count(t.unpricedCalls)],
            ["Subscription calls", count(t.subscriptionCalls)],
          ]}
        />
        {t.unpricedCalls > 0 && (
          <p className="text-xs text-muted-foreground">
            Estimated cost excludes calls without pricing.
          </p>
        )}
        {t.subscriptionCalls > 0 && (
          <p className="text-xs text-muted-foreground">
            Subscription calls are billed by your plan; they are not priced as
            API usage.
          </p>
        )}
        {models.length > 0 && (
          <Table aria-label="Telegram models">
            <TableHeader>
              <TableRow>
                <TableHead>Model</TableHead>
                <TableHead>Calls</TableHead>
                <TableHead>Input / output</TableHead>
                <TableHead>Cached input</TableHead>
                <TableHead>Est. cost</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {models.map((m) => (
                <TableRow key={`${m.provider}/${m.model}`}>
                  <TableCell>
                    <span className="block">{m.model}</span>
                    <span className="text-xs text-muted-foreground">
                      {m.provider}
                    </span>
                  </TableCell>
                  <TableCell>{count(m.calls)}</TableCell>
                  <TableCell>
                    {count(m.promptTokens)} / {count(m.completionTokens)}
                  </TableCell>
                  <TableCell>{count(m.cacheReadTokens)}</TableCell>
                  <TableCell>{cost(m.estimatedCostUsd)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </Section>
      {conversations.length > 0 && (
        <Section title="Conversations">
          <Table aria-label="Telegram conversation metrics">
            <TableHeader>
              <TableRow>
                <TableHead>Conversation</TableHead>
                <TableHead>Received / replies</TableHead>
                <TableHead>Model calls</TableHead>
                <TableHead>Est. cost</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {conversations.map((c) => (
                <TableRow key={c.id}>
                  <TableCell>
                    <Link
                      className="text-accent-foreground hover:underline"
                      to={`/chat/telegram/${encodeURIComponent(c.id)}`}
                    >
                      {c.title}
                    </Link>
                    <span className="block text-xs text-muted-foreground">
                      {label(c.kind)}
                    </span>
                    {c.lastError && (
                      <span className="block text-xs text-destructive">
                        {c.lastError}
                      </span>
                    )}
                  </TableCell>
                  <TableCell>
                    {count(c.totals.receivedMessages)} /{" "}
                    {count(c.totals.replies)}
                  </TableCell>
                  <TableCell>{count(c.totals.llmCalls)}</TableCell>
                  <TableCell>{cost(c.totals.estimatedCostUsd)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Section>
      )}
      {data.generatedAt && (
        <p className="text-xs text-muted-foreground">
          Updated {dateTime(data.generatedAt)}
        </p>
      )}
    </div>
  );
}
function delivery(t: TelegramTotals): [string, string][] {
  return [
    ["Direct replies", count(t.directReplies)],
    ["Proactive replies", count(t.proactiveReplies)],
    ["Silent turns", count(t.silentTurns)],
    ["Cooldown skips", count(t.cooldownSkips)],
    ["Mentions-only skips", count(t.mentionsOnlySkips)],
    ["Failed runs", count(t.failedRuns)],
    ["Pending replies", count(t.pendingReplies)],
    ["Retrying replies", count(t.retryingReplies)],
    ["Cancelled replies", count(t.cancelledReplies)],
    ["Unconfirmed delivery", count(t.unconfirmedReplies)],
    ["Running", count(t.runningRuns)],
    ["Awaiting approval", count(t.awaitingApproval)],
    ["Waiting for input", count(t.awaitingInput)],
  ];
}
