import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ErrorNotice } from "@/components/AsyncContent";
import { PageHeading } from "@/components/PageHeading";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ScrollArea } from "@/components/ui/scroll-area";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import {
  channelKeys,
  channelsApi,
  type TelegramDeliveryTransport,
} from "./api";
import { ChannelMetrics } from "./ChannelMetrics";

export function ChannelsSettings() {
  return (
    <ScrollArea
      className="min-h-0 flex-1"
      viewportProps={{
        className: "settings-page",
        "aria-label": "Channel settings",
      }}
    >
      <div className="settings-column flex flex-col gap-6">
        <PageHeading
          title="Channels"
          subtitle="Connections, account pairing and channel activity."
        />
        <div className="flex flex-col gap-6">
          <TelegramConnection />
          <TelegramDelivery />
          <ChannelMetrics />
        </div>
      </div>
    </ScrollArea>
  );
}
function TelegramConnection() {
  const [token, setToken] = useState("");
  const client = useQueryClient();
  const status = useQuery({
    queryKey: channelKeys.status,
    queryFn: ({ signal }) => channelsApi.status(signal),
    refetchInterval: 5000,
  });
  const savedToken = useQuery({
    queryKey: channelKeys.savedToken,
    queryFn: ({ signal }) => channelsApi.hasSavedToken(signal),
  });
  const pairing = useQuery({
    queryKey: channelKeys.pairing,
    queryFn: ({ signal }) => channelsApi.pairing(signal),
    refetchInterval: 3000,
  });
  const refresh = () => client.invalidateQueries({ queryKey: ["channels"] });
  const connect = useMutation({
    mutationFn: () => channelsApi.connect(token),
    onSuccess: () => {
      setToken("");
      void refresh();
    },
  });
  const cancel = useMutation({
    mutationFn: channelsApi.cancelPairing,
    onSuccess: () => {
      connect.reset();
      void refresh();
    },
  });
  const expires = connect.data ? new Date(connect.data.expires_at) : null;
  const linkActive =
    !!connect.data &&
    pairing.data?.state === "pending" &&
    !!expires &&
    pairing.data.expires_at === connect.data?.expires_at;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Telegram bot</CardTitle>
        <CardDescription>
          {status.data?.state === "connected"
            ? `Bot connected: @${status.data.bot_username ?? "your bot"}`
            : status.data?.enabled === false && savedToken.data
              ? "Your bot token is saved. Telegram is currently turned off."
              : "Connect your bot, then pair your Telegram account."}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          <ErrorNotice
            error={
              status.error ??
              (status.data?.last_error
                ? new Error(status.data.last_error)
                : null)
            }
          />
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              connect.mutate();
            }}
          >
            <div className="flex flex-col gap-2">
              <Label htmlFor="telegram-token">
                {savedToken.data ? "Replace bot token (optional)" : "Bot token"}
              </Label>
              <Input
                id="telegram-token"
                type="password"
                autoComplete="off"
                value={token}
                onChange={(event) => setToken(event.target.value)}
                placeholder="Paste your bot token"
              />
              <p className="text-xs text-muted-foreground">
                {savedToken.data
                  ? "Leave blank to use your saved bot token."
                  : "Create a bot with @BotFather in Telegram and paste its token here."}
              </p>
            </div>
            <Button
              variant={linkActive ? "outline" : "default"}
              type="submit"
              disabled={connect.isPending || cancel.isPending}
            >
              {connect.isPending
                ? "Connecting…"
                : savedToken.data && !status.data?.enabled
                  ? "Enable and pair"
                  : status.data?.state === "connected"
                    ? "Create pairing link"
                    : "Connect and pair"}
            </Button>
          </form>
          <ErrorNotice error={connect.error ?? cancel.error} />
          {status.data?.state === "connected" &&
            pairing.data?.state !== "paired" && (
              <div className="flex flex-col gap-2">
                <h3 className="text-base font-semibold">
                  Pair your Telegram account
                </h3>
                <p className="text-sm text-muted-foreground">
                  Open Telegram and press Start to finish connecting your
                  account.
                </p>
                {!linkActive && (
                  <p className="text-sm text-muted-foreground">
                    Create a pairing link above to continue.
                  </p>
                )}
              </div>
            )}
          {pairing.data?.paired_users.map((user) => (
            <p key={user.user_id} className="text-sm">
              Paired with{" "}
              {user.display_name || user.username || "Telegram account"}
            </p>
          ))}
          {linkActive && (
            <div className="flex flex-col items-start gap-3">
              <p className="text-sm">
                Pairing link expires at{" "}
                {expires.toLocaleTimeString([], {
                  hour: "2-digit",
                  minute: "2-digit",
                })}
                .
              </p>
              <Button
                variant="default"
                nativeButton={false}
                role="link"
                render={
                  <a
                    href={connect.data!.deep_link}
                    target="_blank"
                    rel="noreferrer"
                  />
                }
              >
                Open Telegram
              </Button>
            </div>
          )}
          {pairing.data?.state === "pending" && (
            <Button
              variant="ghost"
              disabled={cancel.isPending}
              onClick={() => cancel.mutate()}
            >
              {cancel.isPending ? "Cancelling…" : "Cancel pairing"}
            </Button>
          )}
          {pairing.data?.state === "paired" && (
            <p role="status" className="text-sm">
              Account paired. Send your bot a message to see the chat in Home.
            </p>
          )}
          {connect.data &&
            !linkActive &&
            pairing.data?.state !== "paired" &&
            pairing.data?.state !== "pending" && (
              <p role="status" className="text-sm">
                Create a new pairing link to continue.
              </p>
            )}
          <ErrorNotice error={pairing.error} />
        </div>
      </CardContent>
    </Card>
  );
}

function TelegramDelivery() {
  const client = useQueryClient();
  const settings = useQuery({
    queryKey: channelKeys.deliverySettings,
    queryFn: ({ signal }) => channelsApi.deliverySettings(signal),
  });
  const [draft, setDraft] = useState<{
    transport: TelegramDeliveryTransport;
    apiId: string;
    apiHash: string;
  } | null>(null);
  const values = draft ?? {
    transport: settings.data?.transport ?? "bot_api",
    apiId: settings.data?.apiId?.toString() ?? "",
    apiHash: "",
  };
  const change = (patch: Partial<typeof values>) => {
    setDraft({ ...values, ...patch });
    save.reset();
    testConnection.reset();
  };
  const id = Number(values.apiId);
  const hash = values.apiHash.trim();
  const valid =
    values.transport === "bot_api" ||
    (Number.isInteger(id) &&
      id > 0 &&
      id <= 2147483647 &&
      (/^[0-9a-fA-F]{32}$/.test(hash) ||
        (!hash && !!settings.data?.hasApiHash)));
  const dirty =
    !!draft &&
    (values.transport !== settings.data?.transport ||
      values.apiId !== (settings.data?.apiId?.toString() ?? "") ||
      !!hash);
  const save = useMutation({
    mutationFn: () =>
      channelsApi.saveDeliverySettings({
        transport: values.transport,
        apiId: values.transport === "mtproto" ? id : null,
        apiHash: hash || undefined,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({
        queryKey: channelKeys.deliverySettings,
      });
      setDraft(null);
    },
  });
  const testConnection = useMutation({ mutationFn: channelsApi.testMtproto });
  return (
    <Card>
      <CardHeader>
        <CardTitle>Telegram send transport</CardTitle>
        <CardDescription>
          Choose how outgoing replies are sent. The bot remains connected for
          incoming messages and pairing.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (valid && dirty && !save.isPending) save.mutate();
          }}
        >
          <ErrorNotice error={settings.error ?? save.error} />
          <RadioGroup
            aria-label="Send transport"
            value={values.transport}
            onValueChange={(value) => {
              if (value === "bot_api" || value === "mtproto")
                change({ transport: value });
            }}
          >
            <div className="flex items-center gap-3">
              <RadioGroupItem id="transport-bot-api" value="bot_api" />
              <Label htmlFor="transport-bot-api">Bot API</Label>
            </div>
            <div className="flex items-center gap-3">
              <RadioGroupItem id="transport-mtproto" value="mtproto" />
              <Label htmlFor="transport-mtproto">MTProto</Label>
            </div>
          </RadioGroup>
          {values.transport === "mtproto" && (
            <div className="grid gap-4 sm:grid-cols-2">
              <div className="flex flex-col gap-2">
                <Label htmlFor="telegram-api-id">Telegram API ID</Label>
                <Input
                  id="telegram-api-id"
                  type="number"
                  min={1}
                  max={2147483647}
                  step={1}
                  value={values.apiId}
                  onChange={(event) => change({ apiId: event.target.value })}
                />
              </div>
              <div className="flex flex-col gap-2">
                <Label htmlFor="telegram-api-hash">Telegram API hash</Label>
                <Input
                  id="telegram-api-hash"
                  type="password"
                  autoComplete="off"
                  value={values.apiHash}
                  onChange={(event) => change({ apiHash: event.target.value })}
                  placeholder={
                    settings.data?.hasApiHash
                      ? "API hash saved; leave blank to keep"
                      : "32-character API hash"
                  }
                />
              </div>
            </div>
          )}
          <p className="text-xs text-muted-foreground">
            Get an API ID and hash from{" "}
            <a
              href="https://my.telegram.org/apps"
              target="_blank"
              rel="noreferrer"
              className="underline underline-offset-4"
            >
              Telegram API development tools
            </a>
            , then save them to activate MTProto. Messages already bound to
            another transport stay paused until you select it again.
          </p>
          <div>
            <Button
              type="submit"
              size="sm"
              disabled={!settings.data || !valid || !dirty || save.isPending}
            >
              {save.isPending ? "Saving…" : "Save transport"}
            </Button>
          </div>
          {save.isSuccess && (
            <p role="status" className="text-sm text-muted-foreground">
              Saved
            </p>
          )}
          {settings.data?.transport === "mtproto" &&
            values.transport === "mtproto" &&
            !dirty && (
              <div className="flex flex-col items-start gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={testConnection.isPending || save.isPending}
                  onClick={() => testConnection.mutate()}
                >
                  {testConnection.isPending
                    ? "Testing…"
                    : "Test MTProto connection"}
                </Button>
                <ErrorNotice
                  error={
                    testConnection.error ??
                    (testConnection.data && !testConnection.data.connected
                      ? new Error(
                          testConnection.data.error ??
                            "MTProto connection failed.",
                        )
                      : null)
                  }
                />
                {testConnection.data?.connected && (
                  <p role="status" className="text-sm text-muted-foreground">
                    MTProto connection verified.
                  </p>
                )}
              </div>
            )}
        </form>
      </CardContent>
    </Card>
  );
}
