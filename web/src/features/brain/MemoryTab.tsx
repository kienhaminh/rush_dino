import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarDays, FileText } from "lucide-react";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { brainKeys, soulMemoryApi, type MemoryFile } from "./api";
import { dailyDate, fileMeta } from "./brain-model";
import { BrainCrumb, BrainGroupLabel, BrainList, BrainRow } from "./BrainList";

const coreName = "MEMORY.md";

function matches(file: MemoryFile, query: string, draft?: string) {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  return (
    file.name.toLowerCase().includes(needle) ||
    (draft ?? file.content).toLowerCase().includes(needle)
  );
}

const shortName = (file: MemoryFile) => file.name.split("/").pop() ?? file.name;

export function MemoryTab() {
  const client = useQueryClient();
  const state = useQuery({
    queryKey: brainKeys.soulMemory,
    queryFn: ({ signal }) => soulMemoryApi.state(signal),
  });
  const [selected, setSelected] = useState(coreName);
  const [query, setQuery] = useState("");
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const save = useMutation({
    mutationFn: ({ file, content }: { file: MemoryFile; content: string }) => {
      const date = dailyDate(file.name);
      return file.name === coreName
        ? soulMemoryApi.saveCoreFile(coreName, content)
        : date
          ? soulMemoryApi.saveDaily(date, content)
          : Promise.reject(new Error(`${file.name} cannot be saved here.`));
    },
    onSuccess: async (_, { file }) => {
      await client.invalidateQueries({ queryKey: brainKeys.soulMemory });
      setDrafts((current) => {
        const rest = { ...current };
        delete rest[file.name];
        return rest;
      });
    },
  });

  const core = state.data?.memory;
  const daily = state.data?.dailyFiles ?? [];
  const all = core ? [core, ...daily] : daily;
  const file = all.find((item) => item.name === selected) ?? core;
  const visibleDaily = daily.filter((item) =>
    matches(item, query, drafts[item.name]),
  );
  const unsaved = (item: MemoryFile) =>
    drafts[item.name] !== undefined && drafts[item.name] !== item.content;
  const choose = (item: MemoryFile) => {
    setSelected(item.name);
    save.reset();
  };

  return (
    <AsyncContent
      pending={state.isPending}
      error={state.error}
      retry={state.refetch}
      pendingTitle="Loading memory…"
      errorTitle="Unable to load memory"
    >
      <div className="brain">
        <BrainList
          label="Memory files"
          placeholder="Find in memory"
          query={query}
          onQuery={setQuery}
        >
          {core && matches(core, query, drafts[core.name]) ? (
            <>
              <BrainGroupLabel>Core</BrainGroupLabel>
              <BrainRow
                selected={file?.name === core.name}
                onSelect={() => choose(core)}
                icon={<FileText className="size-4" />}
                trailing={
                  unsaved(core) ? (
                    <Badge variant="attention">Unsaved</Badge>
                  ) : null
                }
              >
                <span className="brain-mono">{core.name}</span>
              </BrainRow>
            </>
          ) : null}
          <BrainGroupLabel count={daily.length}>Daily notes</BrainGroupLabel>
          {visibleDaily.map((item) => (
            <BrainRow
              key={item.name}
              selected={file?.name === item.name}
              onSelect={() => choose(item)}
              icon={<CalendarDays className="size-4" />}
              trailing={
                unsaved(item) ? (
                  <Badge variant="attention">Unsaved</Badge>
                ) : null
              }
            >
              <span className="brain-mono">{shortName(item)}</span>
            </BrainRow>
          ))}
          {daily.length === 0 ? (
            <p className="brain-list-note">No daily notes yet.</p>
          ) : visibleDaily.length === 0 ? (
            <p className="brain-list-note">No daily notes match.</p>
          ) : null}
        </BrainList>
        {file ? (
          <MemoryEditor
            file={file}
            core={file.name === coreName}
            content={drafts[file.name] ?? file.content}
            onChange={(content) =>
              setDrafts((current) => ({ ...current, [file.name]: content }))
            }
            saving={save.isPending}
            error={save.error}
            onSave={() =>
              save.mutate({ file, content: drafts[file.name] ?? file.content })
            }
            dirty={unsaved(file)}
          />
        ) : (
          <div className="brain-empty">
            <EmptyState
              title="No memory yet"
              description="Dino writes what it learns about you here."
            />
          </div>
        )}
      </div>
    </AsyncContent>
  );
}

function MemoryEditor({
  file,
  core,
  content,
  onChange,
  onSave,
  saving,
  dirty,
  error,
}: {
  file: MemoryFile;
  core: boolean;
  content: string;
  onChange: (content: string) => void;
  onSave: () => void;
  saving: boolean;
  dirty: boolean;
  error: unknown;
}) {
  const name = shortName(file);
  return (
    <section className="brain-editor" aria-label={name}>
      <div className="brain-editor-head">
        <BrainCrumb items={["Memory", core ? "Core" : "Daily notes"]} />
        <div className="brain-title-line">
          <h1 className="brain-title brain-mono">{name}</h1>
          <Badge variant="outline">{core ? "Core memory" : "Daily note"}</Badge>
          <div className="brain-actions">
            <Button type="button" onClick={onSave} disabled={!dirty || saving}>
              {saving ? "Saving…" : "Save"}
            </Button>
          </div>
        </div>
        <p className="brain-meta">{fileMeta(file)}</p>
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div className="brain-editor-body">
          <ErrorNotice error={error} />
          <Textarea
            variant="code"
            aria-label={`Edit ${name}`}
            spellCheck={false}
            value={content}
            disabled={saving}
            onChange={(event) => onChange(event.target.value)}
            onKeyDown={(event) => {
              if (
                (event.metaKey || event.ctrlKey) &&
                event.key.toLowerCase() === "s"
              ) {
                event.preventDefault();
                if (dirty && !saving) onSave();
              }
            }}
          />
        </div>
      </ScrollArea>
    </section>
  );
}
