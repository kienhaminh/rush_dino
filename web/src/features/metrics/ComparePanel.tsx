import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  analysisApi,
  analysisKeys,
  type CatalogDimension,
  type CohortFilter,
  type CompareResponse,
} from "./analysis-api";
import {
  compareRows,
  dimensions,
  hasFilters,
  type AnalysisPanelProps,
} from "./analysisMeta";
import { label } from "./format";
import { MetricsSkeleton } from "./MetricsSkeleton";
import { QueryStatus } from "./QueryStatus";

function CohortPicker({
  title,
  filters,
  setFilters,
  options,
  catalogLoaded,
  catalogError,
}: {
  title: string;
  filters: CohortFilter;
  setFilters: (next: (current: CohortFilter) => CohortFilter) => void;
  options?: Record<CatalogDimension, string[]>;
  catalogLoaded: boolean;
  catalogError: boolean;
}) {
  return (
    <section className="min-w-0">
      <h3 className="mt-0 mb-2">{title}</h3>
      <div>
        {dimensions.map((dimension) => {
          const value = filters[dimension.field] ?? "";
          const available = options?.[dimension.id] ?? [];
          const choices = [...new Set([...available, value].filter(Boolean))];
          return (
            <label
              key={dimension.id}
              className="flex min-h-9 min-w-0 items-center gap-3 text-sm text-secondary-foreground"
            >
              <span className="metrics-muted text-sm">{dimension.label}</span>
              <div className="ml-auto w-[200px] max-w-[75%] min-w-0">
                <Select
                  items={[
                    { value: "", label: "Any" },
                    ...choices.map((choice) => ({
                      value: choice,
                      label:
                        dimension.id === "purpose" ? label(choice) : choice,
                    })),
                  ]}
                  value={value}
                  onValueChange={(next) =>
                    setFilters((current) => ({
                      ...current,
                      [dimension.field]: next || undefined,
                    }))
                  }
                >
                  <SelectTrigger
                    size="sm"
                    variant="secondary"
                    aria-label={`${title} ${dimension.label}`}
                    className="w-full max-w-full"
                    disabled={choices.length === 0}
                  >
                    <SelectValue placeholder="Any" />
                  </SelectTrigger>
                  <SelectContent align="start" alignItemWithTrigger={false}>
                    <SelectGroup>
                      <SelectItem value="">Any</SelectItem>
                      {choices.map((choice) => (
                        <SelectItem key={choice} value={choice}>
                          {dimension.id === "purpose" ? label(choice) : choice}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
                {choices.length === 0 ? (
                  <span className="metrics-muted mt-1 block text-xs">
                    {catalogLoaded
                      ? "No recorded values in this range."
                      : catalogError
                        ? "Options unavailable; retry above."
                        : "Loading recorded values…"}
                  </span>
                ) : null}
              </div>
            </label>
          );
        })}
      </div>
    </section>
  );
}

function CompareTable({ response }: { response: CompareResponse }) {
  const a = response.a?.figures;
  const b = response.b?.figures;
  const delta = response.delta;
  if (!a || !b || !delta)
    return (
      <p className="metrics-muted py-6" role="status">
        The server returned no comparison for these filters.
      </p>
    );

  const rows = compareRows(a, b, delta);
  return (
    <div className="mt-8 min-w-0">
      <table className="metrics-table w-full table-fixed text-xs sm:text-sm">
        <thead>
          <tr>
            <th scope="col" className="w-[40%]">
              Figure
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              A
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              B
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              B − A
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const improved =
              row.better == null || row.delta == null || row.delta === 0
                ? null
                : row.better === "lower"
                  ? row.delta < 0
                  : row.delta > 0;
            const deltaClass =
              improved == null
                ? ""
                : improved
                  ? "text-success"
                  : "text-destructive";
            return (
              <tr key={row.label}>
                <th scope="row" className="break-words text-left font-normal">
                  {row.label}
                </th>
                <td className="break-words text-right font-mono tabular-nums">
                  {row.format(row.a)}
                </td>
                <td className="break-words text-right font-mono tabular-nums">
                  {row.format(row.b)}
                </td>
                <td
                  className={`break-words text-right font-mono tabular-nums ${deltaClass}`}
                  aria-label={`${row.label} change ${row.formatDelta(row.delta)}`}
                >
                  {row.formatDelta(row.delta)}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {response.rolledUpThrough ? (
        <p className="metrics-muted mt-3 text-xs">
          Days through {response.rolledUpThrough} use daily rollups; latency is
          approximate.
        </p>
      ) : null}
    </div>
  );
}

export function ComparePanel({
  from,
  range,
  active = true,
}: AnalysisPanelProps) {
  const [a, setA] = useState<CohortFilter>({});
  const [b, setB] = useState<CohortFilter>({});
  const hasAnyFilters = hasFilters(a) || hasFilters(b);
  const catalog = useQuery({
    enabled: active,
    queryKey: analysisKeys.catalog(from, range),
    queryFn: ({ signal }) => analysisApi.catalog(from, signal),
  });
  const comparison = useQuery({
    queryKey: analysisKeys.compare(from, range, a, b),
    queryFn: ({ signal }) => analysisApi.compare(from, a, b, signal),
    enabled: active && hasAnyFilters,
  });
  const setAFilter = (next: (current: CohortFilter) => CohortFilter) =>
    setA(next);
  const setBFilter = (next: (current: CohortFilter) => CohortFilter) =>
    setB(next);

  if (catalog.isPending) return <MetricsSkeleton view="compare" />;

  return (
    <div className="min-w-0">
      {catalog.isError ? (
        <div
          className="flex flex-wrap items-center justify-between gap-3 text-sm"
          role="status"
        >
          <span className="metrics-muted">
            Recorded filter values could not be loaded. Retry to choose values.
          </span>
          <Button
            size="sm"
            variant="outline"
            onClick={() => void catalog.refetch()}
          >
            Retry options
          </Button>
        </div>
      ) : null}

      <div className="grid min-w-0 grid-cols-2 gap-11 max-lg:gap-7 max-sm:grid-cols-1 max-sm:gap-6">
        <CohortPicker
          title="Cohort A"
          filters={a}
          setFilters={setAFilter}
          options={catalog.data}
          catalogLoaded={catalog.isSuccess}
          catalogError={catalog.isError}
        />
        <CohortPicker
          title="Cohort B"
          filters={b}
          setFilters={setBFilter}
          options={catalog.data}
          catalogLoaded={catalog.isSuccess}
          catalogError={catalog.isError}
        />
      </div>

      {!hasAnyFilters ? (
        <p className="metrics-muted mt-7">
          Choose at least one filter for cohort A or B to compare them.
        </p>
      ) : (
        <>
          <QueryStatus
            view="compare"
            pending={comparison.isPending}
            error={comparison.error}
            retry={comparison.refetch}
          />
          {comparison.data && !comparison.isError ? (
            <CompareTable response={comparison.data} />
          ) : null}
        </>
      )}
    </div>
  );
}
