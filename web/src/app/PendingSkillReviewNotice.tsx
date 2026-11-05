import { useState } from "react";
import { Link } from "react-router-dom";
import { X } from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";

type Review = { id: string };
type Seen = { reviews: Review[]; arrivals: string[] };

export function PendingSkillReviewNotice({ reviews }: { reviews?: Review[] }) {
  const [seen, setSeen] = useState<Seen | null>(null);
  if (reviews && seen?.reviews !== reviews) {
    const current = new Set(reviews.map((review) => review.id));
    const previous = new Set(seen?.reviews.map((review) => review.id));
    setSeen({
      reviews,
      arrivals: seen
        ? [
            ...seen.arrivals.filter((id) => current.has(id)),
            ...reviews
              .filter((review) => !previous.has(review.id))
              .map((review) => review.id),
          ]
        : [],
    });
  }
  const count = seen?.arrivals.length ?? 0;
  if (!count) return null;
  const dismiss = () =>
    setSeen((value) => (value ? { ...value, arrivals: [] } : value));
  return (
    <Alert
      appearance="inline"
      role="status"
      className="flex flex-wrap items-center"
    >
      <AlertDescription className="min-w-48 flex-1">
        {count} new skill {count === 1 ? "proposal is" : "proposals are"} ready
        to review.
      </AlertDescription>
      <Button
        size="sm"
        variant="outline"
        nativeButton={false}
        render={<Link to="/learning" onClick={dismiss} />}
      >
        View Learning
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        aria-label="Dismiss skill proposal notice"
        onClick={dismiss}
      >
        <X aria-hidden="true" />
      </Button>
    </Alert>
  );
}
