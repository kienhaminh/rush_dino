import { useMutation, useQueryClient } from "@tanstack/react-query";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { Config, PermissionPolicy } from "./api";

const policies: {
  value: PermissionPolicy;
  label: string;
  description: string;
  icon: QuietIconName;
}[] = [
  {
    value: "standard",
    label: "Standard",
    icon: "securityStandard",
    description:
      "Uses the shell sandbox when available and asks for approval when needed.",
  },
  {
    value: "auto_review",
    label: "Auto Review",
    icon: "securityReview",
    description:
      "Automatically approves routine workspace work, including bounded cleanup. Asks for potentially unsafe or unclear actions. Keeps the shell sandbox and requires TypeSafe.",
  },
  {
    value: "full_access",
    label: "Full Access",
    icon: "securityFull",
    description:
      "Removes the agent shell sandbox and approvals. Commands can access your account; workspace-only limits still apply.",
  },
];

export function SecuritySettings({ config }: { config: Config }) {
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: (value: PermissionPolicy) =>
      settingsApi.saveSecurity({ permission_policy: value }),
    onSuccess: (updated) => {
      client.setQueryData(settingsKeys.config, updated);
    },
  });
  const sandboxMutation = useMutation({
    mutationFn: (on: boolean) => settingsApi.saveSecurity({ sandbox: on }),
    onSuccess: (updated) => {
      client.setQueryData(settingsKeys.config, updated);
    },
  });
  const sandbox = sandboxMutation.isPending
    ? sandboxMutation.variables
    : config.security.sandbox !== false;
  const policy = mutation.isPending
    ? mutation.variables
    : config.security.permission_policy;
  const selected = policies.find((option) => option.value === policy);
  return (
    <div>
      <div className="settings-row settings-row-wrap">
        <div className="settings-row-content">
          <p className="settings-row-name">Permission policy</p>
          <p className="settings-row-description">{selected?.description}</p>
          <p className="settings-row-note">
            All bots share this local workspace and saved connections; use each
            bot&apos;s Oversight level (Hand over, Review, Approve) to gate
            risky or irreversible actions.
          </p>
        </div>
        <Select
          items={policies}
          value={policy}
          disabled={mutation.isPending}
          onValueChange={(next) => {
            if (next && next !== config.security.permission_policy) {
              mutation.mutate(next as PermissionPolicy);
            }
          }}
        >
          <SelectTrigger
            aria-label="Permission policy"
            className="w-40 shrink-0"
            variant={policy === "full_access" ? "destructive" : "default"}
          >
            {selected && <QuietIcon name={selected.icon} />}
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end" alignItemWithTrigger={false}>
            <SelectGroup>
              {policies.map((option) => (
                <SelectItem
                  key={option.value}
                  value={option.value}
                  variant={
                    option.value === "full_access" ? "destructive" : "default"
                  }
                >
                  <QuietIcon name={option.icon} />
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </div>
      <div className="settings-row">
        <div className="settings-row-content">
          <p className="settings-row-name">Sandbox</p>
          <p className="settings-row-description">
            {sandbox
              ? "Agent shell commands can write only in their workspace, the temp folders and package caches. Tools that start their own sandbox, such as Codex, cannot run."
              : "Agent shell commands run without the write fence, Build and Research sessions included. Standard asks and Auto Review reviews dangerous commands (while routine workspace commands run); Full Access skips command checks."}
          </p>
        </div>
        <Switch
          aria-label="Sandbox"
          checked={sandbox}
          disabled={sandboxMutation.isPending}
          onCheckedChange={(checked) =>
            sandboxMutation.mutate(Boolean(checked))
          }
        />
      </div>
      <ErrorNotice error={mutation.error} />
      <ErrorNotice error={sandboxMutation.error} />
      {(mutation.isPending || sandboxMutation.isPending) && (
        <p className="settings-row-description" role="status">
          Saving…
        </p>
      )}
    </div>
  );
}
