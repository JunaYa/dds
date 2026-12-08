import type { CareRecord, RecordType } from "./model";

const WINDOW_DAYS = 14;

export function shiftDay(day: string, days: number) {
  const date = new Date(`${day}T12:00`);
  date.setDate(date.getDate() + days);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/**
 * The types this child records most over the last two weeks, topped up from
 * the configured order. Returned in configured order so positions stay put
 * as usage shifts.
 */
export function commonTypes(types: RecordType[], records: CareRecord[], day: string, limit = 4) {
  const since = shiftDay(day, -(WINDOW_DAYS - 1));
  const uses = new Map<string, number>();
  for (const record of records) {
    const date = record.time.slice(0, 10);
    if (date >= since && date <= day) uses.set(record.type, (uses.get(record.type) ?? 0) + 1);
  }
  const ranked = types
    .map((type, index) => ({ type, index, count: uses.get(type.id) ?? 0 }))
    .sort((a, b) => b.count - a.count || a.index - b.index)
    .slice(0, limit);
  return ranked.sort((a, b) => a.index - b.index).map(({ type }) => type);
}

/** The latest record time per type, as local `YYYY-MM-DDTHH:mm` strings. */
export function lastRecordTimes(records: CareRecord[]) {
  const latest = new Map<string, string>();
  for (const record of records) {
    const current = latest.get(record.type);
    if (!current || record.time > current) latest.set(record.type, record.time);
  }
  return latest;
}

