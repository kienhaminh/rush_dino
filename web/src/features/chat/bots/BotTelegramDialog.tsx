import { useId, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, Check, Copy, ExternalLink } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { StatusDot } from "@/components/ui/status-dot";
import {
  agentKeys,
  agentsApi,
  type BotTelegramStatus,
} from "@/features/agents/api";

export function BotTelegramDialog({
  agentId,
  name,
  onClose,
}: {
  agentId: string;
  name: string;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const tokenId = useId();
  const tokenHelpId = useId();
  const tokenErrorId = useId();
  const tokenInputRef = useRef<HTMLInputElement>(null);

  const [token, setToken] = useState("");
  const [showToken, setShowToken] = useState(false);
  const [validationError, setValidationError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const statusQuery = useQuery({
    queryKey: agentKeys.telegram(agentId),
    queryFn: ({ signal }) => agentsApi.getTelegram(agentId, signal),
    refetchInterval: (query) =>
      query.state.data?.state === "pairing" ? 2500 : false,
  });

  const syncStatus = (next: BotTelegramStatus) => {
    client.setQueryData(agentKeys.telegram(agentId), next);
    void client.invalidateQueries({ queryKey: agentKeys.telegram(agentId) });
  };

  const connectMutation = useMutation({
    mutationFn: (botToken: string) =>
      agentsApi.connectTelegram(agentId, botToken),
    onSuccess: (next) => {
      setToken("");
      setValidationError(null);
      syncStatus(next);
    },
  });

  const pairMutation = useMutation({
    mutationFn: () => agentsApi.regenerateTelegramPairing(agentId),
    onSuccess: syncStatus,
  });

  const disconnectMutation = useMutation({
    mutationFn: () => agentsApi.disconnectTelegram(agentId),
    onSuccess: (next) => {
      setToken("");
      setValidationError(null);
      syncStatus(next);
    },
  });

  const status = statusQuery.data;
  const busy =
    connectMutation.isPending ||
    pairMutation.isPending ||
    disconnectMutation.isPending;
  const activeError =
    statusQuery.error ??
    connectMutation.error ??
    pairMutation.error ??
    disconnectMutation.error;

  const pairCommand = status?.pairingCode
    ? `/pair ${status.pairingCode}`
    : null;

  async function handleCopyCommand() {
    if (!pairCommand || !navigator.clipboard?.writeText) return;
    try {
      await navigator.clipboard.writeText(pairCommand);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      setCopied(false);
    }
  }

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = token.trim();
    if (!trimmed) {
      setValidationError("Enter a Telegram bot token from @BotFather.");
      tokenInputRef.current?.focus();
      return;
    }
    setValidationError(null);
    connectMutation.mutate(trimmed);
  }

  const botHandle = status?.botUsername ? `@${status.botUsername}` : null;

  return (
    <Modal title={`Telegram · ${name}`} onClose={onClose} busy={busy}>
      <div className="flex flex-col gap-4">
        <ErrorNotice error={activeError} />

        {status?.state === "error" && status.lastError && (
          <Alert variant="destructive" appearance="boxed">
            <AlertCircle />
            <AlertDescription>{status.lastError}</AlertDescription>
          </Alert>
        )}

        {status?.state === "connected" && (
          <div className="flex flex-col rounded-xl border border-border bg-card p-1">
            <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
              <div className="flex items-center gap-2 text-sm font-medium">
                <StatusDot status="done" />
                <span>Connected</span>
                {botHandle && <Badge variant="secondary">{botHandle}</Badge>}
              </div>
              <span className="text-xs text-muted-foreground">
                {status.allowedUsername
                  ? `Paired with @${status.allowedUsername}`
                  : status.allowedChatId
                    ? `Chat ID ${status.allowedChatId}`
                    : "Private DM paired"}
              </span>
            </div>
          </div>
        )}

        {status?.state === "pairing" && (
          <div className="flex flex-col rounded-xl border border-border bg-card p-1">
            <div className="flex flex-col gap-3 px-3 py-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-sm font-medium">
                  <StatusDot status="waiting" />
                  <span>Waiting for private Telegram message</span>
                </div>
                {status.botUsername && (
                  <a
                    href={`https://t.me/${encodeURIComponent(status.botUsername)}`}
                    target="_blank"
                    rel="noreferrer noopener"
                    className="inline-flex items-center gap-1 text-xs text-accent-foreground underline"
                  >
                    Open {botHandle}
                    <ExternalLink className="size-3" aria-hidden="true" />
                  </a>
                )}
              </div>
              {pairCommand ? (
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-muted px-3 py-2">
                  <code className="font-mono text-xs">{pairCommand}</code>
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    onClick={() => void handleCopyCommand()}
                  >
                    {copied ? (
                      <Check className="size-3" aria-hidden="true" />
                    ) : (
                      <Copy className="size-3" aria-hidden="true" />
                    )}
                    {copied ? "Copied" : "Copy command"}
                  </Button>
                </div>
              ) : (
                <p className="text-xs text-muted-foreground">
                  The previous pairing code expired. Generate a new code to pair
                  your Telegram chat.
                </p>
              )}
              <p className="text-xs text-muted-foreground">
                Open a private chat with your bot in Telegram and send this
                command. Only the paired private chat can message {name}.
              </p>
              {copied && (
                <span role="status" className="sr-only">
                  Pairing command copied
                </span>
              )}
            </div>
          </div>
        )}

        <form
          onSubmit={handleSubmit}
          className="flex flex-col gap-3"
          noValidate
        >
          <Field data-invalid={validationError ? "true" : undefined}>
            <FieldLabel htmlFor={tokenId}>
              {status?.tokenConfigured ? "Replace bot token" : "Bot token"}
            </FieldLabel>
            <div className="flex items-center gap-2">
              <Input
                ref={tokenInputRef}
                id={tokenId}
                name="botToken"
                type={showToken ? "text" : "password"}
                autoComplete="new-password"
                autoCorrect="off"
                autoCapitalize="none"
                spellCheck={false}
                value={token}
                aria-invalid={Boolean(validationError) || undefined}
                aria-describedby={
                  validationError
                    ? `${tokenHelpId} ${tokenErrorId}`
                    : tokenHelpId
                }
                onChange={(event) => {
                  setToken(event.target.value);
                  if (validationError) setValidationError(null);
                }}
              />
              <Button
                type="button"
                variant="outline"
                size="sm"
                aria-pressed={showToken}
                onClick={() => setShowToken((current) => !current)}
              >
                {showToken ? "Hide" : "Show"}
              </Button>
            </div>
            <FieldDescription id={tokenHelpId}>
              Create a bot with{" "}
              <a
                href="https://t.me/BotFather"
                target="_blank"
                rel="noreferrer noopener"
              >
                @BotFather
              </a>{" "}
              in Telegram, copy the token (for example{" "}
              <code className="font-mono">123456:ABC...</code>), and paste it
              here.
            </FieldDescription>
            {validationError && (
              <FieldError id={tokenErrorId}>{validationError}</FieldError>
            )}
          </Field>

          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              size="sm"
              disabled={connectMutation.isPending}
            >
              {connectMutation.isPending
                ? "Connecting…"
                : status?.tokenConfigured
                  ? "Save token"
                  : "Connect"}
            </Button>
            {status?.tokenConfigured && (
              <>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => pairMutation.mutate()}
                >
                  {pairMutation.isPending
                    ? "Generating…"
                    : status.paired
                      ? "Pair another chat"
                      : "New code"}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="destructive"
                  disabled={busy}
                  onClick={() => disconnectMutation.mutate()}
                >
                  {disconnectMutation.isPending
                    ? "Disconnecting…"
                    : "Disconnect"}
                </Button>
              </>
            )}
          </div>
        </form>
      </div>
    </Modal>
  );
}
