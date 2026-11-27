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
      <ErrorNotice error={mutation.error} />
      {mutation.isPending && (
        <p className="settings-row-description" role="status">
          Saving…
        </p>
      )}
    </div>
  );
}
