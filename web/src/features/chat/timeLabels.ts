const GAP_MS = 30 * 60 * 1000;

function dayKey(date: Date): string {
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
}

function dayName(date: Date, now: Date): string {
  if (dayKey(date) === dayKey(now)) return "Today";
  const yesterday = new Date(now);
  yesterday.setDate(yesterday.getDate() - 1);
  if (dayKey(date) === dayKey(yesterday)) return "Yesterday";
  const options: Intl.DateTimeFormatOptions = {
    day: "numeric",
    month: "short",
  };
  if (date.getFullYear() !== now.getFullYear()) options.year = "numeric";
  return new Intl.DateTimeFormat(undefined, options).format(date);
}

/** The clock time of a message, 24-hour, without a leading zero on the hour. */
export function clockTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return `${date.getHours()}:${String(date.getMinutes()).padStart(2, "0")}`;
}

/**
 * The time label above a message: on the first message of a day and after a
 * gap of 30 minutes or more since the previous one; otherwise none.
 */
export function timeLabel(
  iso: string,
  previousIso: string | null,
  now: Date,
): string | null {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  if (previousIso) {
    const previous = new Date(previousIso);
    if (
      !Number.isNaN(previous.getTime()) &&
      dayKey(previous) === dayKey(date) &&
      date.getTime() - previous.getTime() < GAP_MS
    )
      return null;
  }
  return `${dayName(date, now)} ${clockTime(iso)}`;
}
