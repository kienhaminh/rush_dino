import { ShieldAlert } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";

/** Asks the operator to check a project's `.git` after a removed session could write it, before
 * the server runs git there for a new session's working copy (docs/features/spaces.md). */
export function ProjectReviewNotice({
  projectName,
  confirming,
  onConfirm,
}: {
  projectName: string;
  confirming: boolean;
  onConfirm: () => void;
}) {
  return (
    <Alert appearance="inline">
      <ShieldAlert />
      <AlertTitle>Check {projectName} before its next session</AlertTitle>
      <AlertDescription>
        <p>
          A removed session worked in this folder itself, so its bots could have
          changed the repository&apos;s git setup. Look for anything you did not
          add in <code>.git/config</code>, <code>.git/hooks</code> and{" "}
          <code>.git/info/attributes</code>, then confirm.
        </p>
        <Button
          size="sm"
          variant="secondary"
          className="mt-2"
          disabled={confirming}
          onClick={onConfirm}
        >
          I checked it, start the session
        </Button>
      </AlertDescription>
    </Alert>
  );
}
