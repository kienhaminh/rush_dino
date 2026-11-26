import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { brainKeys, pinnedApi, type PinnedInstruction } from "./api";
import { formatUpdated } from "./brain-model";

function PinCard({ pin }: { pin: PinnedInstruction }) {
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(pin.text);
  const [attribute, setAttribute] = useState(pin.attribute);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const updateMutation = useMutation({
    mutationFn: () =>
      pinnedApi.update(pin.id, {
        text: text.trim(),
        attribute: attribute.trim(),
      }),
    onSuccess: async () => {
      setEditing(false);
      await client.invalidateQueries({ queryKey: brainKeys.pins });
    },
  });

  const deleteMutation = useMutation({
    mutationFn: () => pinnedApi.remove(pin.id),
    onSuccess: () => client.invalidateQueries({ queryKey: brainKeys.pins }),
  });

  return (
    <Card size="sm">
      <CardContent>
        {editing ? (
          <div className="flex flex-col gap-3">
            <FieldGroup>
              <Field>
                <FieldLabel>Rule / instruction</FieldLabel>
                <Textarea
                  rows={3}
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel>Category / topic (optional)</FieldLabel>
                <Input
                  value={attribute}
                  placeholder="coding style, tone, deploy rules…"
                  onChange={(e) => setAttribute(e.target.value)}
                />
              </Field>
            </FieldGroup>
            <ErrorNotice error={updateMutation.error} />
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={updateMutation.isPending}
                onClick={() => {
                  setText(pin.text);
                  setAttribute(pin.attribute);
                  setEditing(false);
                }}
              >
                Cancel
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={!text.trim() || updateMutation.isPending}
                onClick={() => updateMutation.mutate()}
              >
                {updateMutation.isPending ? "Saving…" : "Save"}
              </Button>
            </div>
          </div>
        ) : (
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {pin.attribute ? (
                  <Badge variant="outline">{pin.attribute}</Badge>
                ) : null}
                <Badge variant={pin.delivered ? "positive" : "attention"}>
                  {pin.delivered ? "In prompt budget" : "Over budget"}
                </Badge>
                <span className="text-xs text-muted-foreground">
                  Updated {formatUpdated(pin.updatedAt)}
                </span>
              </div>
              <p className="mt-2 whitespace-pre-wrap text-sm">{pin.text}</p>
            </div>
            <div className="flex items-center gap-1.5">
              <Button
                type="button"
                size="xs"
                variant="outline"
                onClick={() => setEditing(true)}
              >
                Edit
              </Button>
              {!confirmDelete ? (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-label="Delete rule"
                  onClick={() => setConfirmDelete(true)}
                >
                  <Trash2 />
                </Button>
              ) : (
                <>
                  <Button
                    type="button"
                    size="xs"
                    variant="destructive"
                    disabled={deleteMutation.isPending}
                    onClick={() => deleteMutation.mutate()}
                  >
                    Confirm
                  </Button>
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    onClick={() => setConfirmDelete(false)}
                  >
                    Cancel
                  </Button>
                </>
              )}
            </div>
          </div>
        )}
        <ErrorNotice error={deleteMutation.error} />
      </CardContent>
    </Card>
  );
}

export function PinsTab() {
  const formId = useId();
  const client = useQueryClient();
  const [creating, setCreating] = useState(false);
  const [text, setText] = useState("");
  const [attribute, setAttribute] = useState("");

  const pinsQuery = useQuery({
    queryKey: brainKeys.pins,
    queryFn: ({ signal }) => pinnedApi.list(signal),
  });

  const createMutation = useMutation({
    mutationFn: () => pinnedApi.create(text.trim(), attribute),
    onSuccess: async () => {
      setText("");
      setAttribute("");
      setCreating(false);
      await client.invalidateQueries({ queryKey: brainKeys.pins });
    },
  });

  const pins = pinsQuery.data?.pins ?? [];
  const budgetChars = pinsQuery.data?.budgetChars ?? 0;
  const deliveredChars = pins
    .filter((p) => p.delivered)
    .reduce((sum, p) => sum + p.text.length, 0);

  return (
    <ScrollArea className="min-h-0 flex-1" viewportProps={{ className: "page" }}>
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 pb-8">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h1 className="text-base font-semibold">Pinned Rules & Instructions</h1>
            <p className="text-xs text-muted-foreground">
              Standing rules injected into Dino&apos;s prompt automatically.
              {budgetChars > 0
                ? ` Budget: ${deliveredChars} / ${budgetChars} chars.`
                : ""}
            </p>
          </div>
          <Button
            type="button"
            size="sm"
            onClick={() => setCreating((v) => !v)}
          >
            <Plus />
            {creating ? "Close" : "Pin rule"}
          </Button>
        </div>

        {creating ? (
          <Card size="sm">
            <CardContent>
              <form
                id={formId}
                className="flex flex-col gap-3"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (text.trim()) createMutation.mutate();
                }}
              >
                <CardTitle>Add standing instruction</CardTitle>
                <FieldGroup>
                  <Field>
                    <FieldLabel htmlFor={`${formId}-text`}>
                      Instruction
                    </FieldLabel>
                    <Textarea
                      id={`${formId}-text`}
                      rows={3}
                      required
                      placeholder="Always explain financial assumptions before projecting runway."
                      value={text}
                      onChange={(e) => setText(e.target.value)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor={`${formId}-attr`}>
                      Topic tag (optional)
                    </FieldLabel>
                    <Input
                      id={`${formId}-attr`}
                      placeholder="reporting, communication, git…"
                      value={attribute}
                      onChange={(e) => setAttribute(e.target.value)}
                    />
                  </Field>
                </FieldGroup>
                <ErrorNotice error={createMutation.error} />
                <div className="flex justify-end gap-2">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => setCreating(false)}
                  >
                    Cancel
                  </Button>
                  <Button
                    type="submit"
                    size="sm"
                    disabled={!text.trim() || createMutation.isPending}
                  >
                    {createMutation.isPending ? "Pinning…" : "Save rule"}
                  </Button>
                </div>
              </form>
            </CardContent>
          </Card>
        ) : null}

        <AsyncContent
          pending={pinsQuery.isPending}
          error={pinsQuery.error}
          retry={pinsQuery.refetch}
        >
          {pins.length === 0 ? (
            <EmptyState
              title="No pinned rules yet"
              description="Pin standing instructions or preferences so Dino remembers them on every turn."
            />
          ) : (
            <div className="flex flex-col gap-2.5">
              {pins.map((pin) => (
                <PinCard key={pin.id} pin={pin} />
              ))}
            </div>
          )}
        </AsyncContent>
      </div>
    </ScrollArea>
  );
}
