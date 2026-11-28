import { Plus, Table2, X } from "lucide-react";
import { cn } from "cn";
import type { TableBlock } from "./api";
import { boardGroups, newId } from "./officeModel";

const MAX_COLUMNS = 12;
const MAX_ROWS = 200;

const cellInput =
  "h-[34px] w-full min-w-0 bg-transparent px-2 text-foreground outline-none focus-visible:bg-muted";

/** An inline database: a name, text columns, rows, and a Table or Board view. */
export function TableBlockView({
  table,
  onChange,
}: {
  table: TableBlock;
  onChange: (next: TableBlock) => void;
}) {
  const setCell = (rowId: string, columnId: string, value: string) =>
    onChange({
      ...table,
      rows: table.rows.map((row) =>
        row.id === rowId
          ? { ...row, cells: { ...row.cells, [columnId]: value } }
          : row,
      ),
    });
  const addRow = (cells: Record<string, string> = {}) =>
    onChange({ ...table, rows: [...table.rows, { id: newId(), cells }] });
  const groupColumn =
    table.groupBy ?? table.columns[1]?.id ?? table.columns[0]?.id;
  const nameColumn = table.columns[0]?.id;

  return (
    <div className="my-3.5">
      <div className="mb-1.5 flex items-center gap-2 text-lg font-semibold">
        <Table2 className="size-4 text-icon" aria-hidden="true" />
        <input
          aria-label="Table name"
          value={table.name}
          placeholder="Untitled"
          onChange={(event) => onChange({ ...table, name: event.target.value })}
          className="min-w-0 bg-transparent outline-none placeholder:text-subtle-foreground"
          size={Math.max(6, table.name.length + 1)}
        />
        <div
          role="tablist"
          aria-label="Table view"
          className="ml-2.5 flex gap-0.5"
        >
          {(["table", "board"] as const).map((view) => (
            <button
              key={view}
              type="button"
              role="tab"
              aria-selected={table.view === view}
              onClick={() => onChange({ ...table, view })}
              className={cn(
                "flex h-6 items-center rounded-sm px-2 text-xs font-medium text-subtle-foreground",
                table.view === view && "bg-muted text-foreground",
              )}
            >
              {view === "table" ? "Table" : "Board"}
            </button>
          ))}
        </div>
      </div>

      {table.view === "table" ? (
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-sm">
            <thead>
              <tr>
                {table.columns.map((column, index) => (
                  <th
                    key={column.id}
                    scope="col"
                    className={cn(
                      "h-8 border-y border-hair p-0 text-left font-normal text-subtle-foreground",
                      index > 0 && "border-l",
                    )}
                  >
                    <input
                      aria-label={`Column ${index + 1} name`}
                      value={column.name}
                      onChange={(event) =>
                        onChange({
                          ...table,
                          columns: table.columns.map((c) =>
                            c.id === column.id
                              ? { ...c, name: event.target.value }
                              : c,
                          ),
                        })
                      }
                      className="h-8 w-full bg-transparent px-2 outline-none focus-visible:bg-muted"
                    />
                  </th>
                ))}
                <th className="w-8 border-y border-l border-hair p-0">
                  <button
                    type="button"
                    aria-label="Add column"
                    disabled={table.columns.length >= MAX_COLUMNS}
                    onClick={() =>
                      onChange({
                        ...table,
                        columns: [...table.columns, { id: newId(), name: "" }],
                      })
                    }
                    className="grid size-8 place-items-center text-icon hover:bg-muted disabled:opacity-40"
                  >
                    <Plus className="size-3.5" />
                  </button>
                </th>
              </tr>
            </thead>
            <tbody>
              {table.rows.map((row, rowIndex) => (
                <tr key={row.id} className="group/tr">
                  {table.columns.map((column, index) => (
                    <td
                      key={column.id}
                      className={cn(
                        "border-b border-hair p-0",
                        index > 0 && "border-l",
                        index === 0 && "font-medium",
                      )}
                    >
                      <input
                        aria-label={`${column.name || `Column ${index + 1}`}, row ${rowIndex + 1}`}
                        value={row.cells[column.id] ?? ""}
                        onChange={(event) =>
                          setCell(row.id, column.id, event.target.value)
                        }
                        className={cellInput}
                      />
                    </td>
                  ))}
                  <td className="w-8 border-b border-l border-hair p-0">
                    <button
                      type="button"
                      aria-label={`Delete row ${rowIndex + 1}`}
                      onClick={() =>
                        onChange({
                          ...table,
                          rows: table.rows.filter((r) => r.id !== row.id),
                        })
                      }
                      className="grid size-8 place-items-center text-icon opacity-0 group-hover/tr:opacity-100 hover:bg-muted focus-visible:opacity-100"
                    >
                      <X className="size-3.5" />
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <button
            type="button"
            onClick={() => addRow()}
            disabled={table.rows.length >= MAX_ROWS}
            className="flex h-8 w-full items-center gap-1.5 px-2 text-sm text-subtle-foreground hover:bg-muted disabled:opacity-40"
          >
            <Plus className="size-3.5" aria-hidden="true" />
            New
          </button>
        </div>
      ) : (
        <div className="flex gap-3 overflow-x-auto pb-1">
          {boardGroups(table).map((group) => (
            <section
              key={group.key || "__none"}
              aria-label={group.label}
              className="flex w-56 shrink-0 flex-col gap-1.5 rounded-md bg-item p-2"
            >
              <h3 className="flex items-center gap-2 px-1 text-xs font-medium text-muted-foreground">
                {group.label}
                <span className="text-subtle-foreground">
                  {group.rows.length}
                </span>
              </h3>
              {group.rows.map((row) => (
                <div
                  key={row.id}
                  className="rounded-md bg-item-raised px-2.5 py-2 text-sm font-medium"
                >
                  {(nameColumn && row.cells[nameColumn]?.trim()) || "Untitled"}
                  {table.columns.slice(1).map((column) =>
                    column.id !== groupColumn && row.cells[column.id] ? (
                      <p
                        key={column.id}
                        className="mt-0.5 text-xs font-normal text-subtle-foreground"
                      >
                        {row.cells[column.id]}
                      </p>
                    ) : null,
                  )}
                </div>
              ))}
              <button
                type="button"
                disabled={table.rows.length >= MAX_ROWS}
                onClick={() =>
                  addRow(
                    groupColumn && group.key
                      ? { [groupColumn]: group.key }
                      : {},
                  )
                }
                className="flex h-7 items-center gap-1.5 rounded-md px-1 text-xs text-subtle-foreground hover:bg-muted disabled:opacity-40"
              >
                <Plus className="size-3.5" aria-hidden="true" />
                New
              </button>
            </section>
          ))}
        </div>
      )}
    </div>
  );
}
