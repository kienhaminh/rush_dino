import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
  SelectGroup,
} from "@/components/ui/select";
import { ContextContent } from "./ContextContent";
import { CodeBlock } from "@/components/conversation/CodeBlock";
import { Separator } from "@/components/ui/separator";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { request, segment } from "@/lib/http";

type Snapshot = {
  sections: { label: string; content: string; truncated: boolean }[];
};

export function ContextDetails({
  traceId,
  spanId,
  model,
  excerpt,
}: {
  traceId: string;
  spanId: string;
  model: string | null;
  excerpt?: string | null;
}) {
  const [open, setOpen] = useState(false);
  const [view, setView] = useState("formatted");
  const [selected, setSelected] = useState("System prompt");
  const snapshot = useQuery({
    queryKey: ["request-context", traceId, spanId],
    queryFn: ({ signal }) =>
      request<Snapshot | null>(
        `/api/traces/${segment(traceId)}/spans/${segment(spanId)}/context`,
        { signal },
      ),
    enabled: open,
    staleTime: Infinity,
  });
  const section = snapshot.data?.sections.find(
    (item) => item.label === selected,
  );
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Button
        size="sm"
        variant="outline"
        className="flex-1"
        onClick={() => setOpen(true)}
      >
        View context
      </Button>
      {open && (
        <DialogContent size="wide" layout="panel">
          <div className="p-4 pr-10">
            <DialogHeader>
              <DialogTitle>Context details</DialogTitle>
              <DialogDescription>
                Latest recorded request{model ? ` · ${model}` : ""}
              </DialogDescription>
            </DialogHeader>
          </div>
          {snapshot.data && (
            <div className="flex flex-wrap items-center justify-between gap-2 px-4 pb-4">
              <Select
                value={selected}
                onValueChange={(value) => {
                  if (value) setSelected(value);
                }}
              >
                <SelectTrigger aria-label="Context section">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    {snapshot.data.sections.map((item) => (
                      <SelectItem key={item.label} value={item.label}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>
              <ToggleGroup
                variant="segmented"
                size="sm"
                value={[view]}
                onValueChange={(values) => {
                  if (values[0]) setView(values[0]);
                }}
                aria-label="Content display"
              >
                <ToggleGroupItem value="formatted">Formatted</ToggleGroupItem>
                <ToggleGroupItem value="raw">Raw</ToggleGroupItem>
              </ToggleGroup>
            </div>
          )}
          <Separator />
          <ScrollArea key={selected + view} className="min-h-0 flex-1">
            <div className="flex min-w-0 flex-col gap-4 p-4">
              {snapshot.isPending ? (
                <p role="status">Loading context…</p>
              ) : snapshot.isError ? (
                <div role="alert">
                  <p>Could not load context.</p>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => void snapshot.refetch()}
                  >
                    Try again
                  </Button>
                </div>
              ) : snapshot.data ? (
                <>
                  {section?.truncated && (
                    <p className="text-muted-foreground">
                      This section was shortened to fit the saved context limit.
                    </p>
                  )}
                  {section?.content ? (
                    view === "raw" ? (
                      <CodeBlock code={section.content} />
                    ) : (
                      <ContextContent
                        label={selected}
                        content={section.content}
                      />
                    )
                  ) : (
                    <p className="text-sm text-muted-foreground">
                      No text in this section.
                    </p>
                  )}
                </>
              ) : (
                <>
                  <p className="text-muted-foreground">
                    Detailed context was not saved for this request. New
                    messages record it automatically.
                  </p>
                  {excerpt && (
                    <>
                      <h3 className="font-medium">Saved input excerpt</h3>
                      <CodeBlock code={excerpt} />
                    </>
                  )}
                </>
              )}
            </div>
          </ScrollArea>
          {snapshot.data && (
            <p className="px-4 py-3 text-xs text-muted-foreground">
              Captured before provider formatting. Credentials are redacted.
            </p>
          )}
        </DialogContent>
      )}
    </Dialog>
  );
}
