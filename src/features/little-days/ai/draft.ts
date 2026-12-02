import { localDateTime, type CareRecord, type Field, type RecordType, type Values } from "../domain/model";
import type { Clock, Quantity, RecordIntent } from "./intent";

export type Hint = { key: string; params?: Record<string, string | number> };
export type RecordDraft = Pick<CareRecord, "values" | "time" | "source"> & { note: string };
export type WeightUnit = "kg" | "斤" | "lb";
export const WEIGHT_UNITS: WeightUnit[] = ["kg", "斤", "lb"];
export type Answers = { weightUnit?: WeightUnit };
export type DraftOutcome =
  | { status: "draft"; type: RecordType; draft: RecordDraft; hints: Hint[] }
  | { status: "question"; question: "weight-unit"; hints: Hint[] }
  | { status: "unsupported"; reason: "unknown" | "appointment" | "type-changed" | "remaining-exceeds" | "future-time" };

export type DraftContext = {
  types: RecordType[];
  /** Device time captured when the text was submitted; retries reuse it. */
  now: Date;
  requestId: string;
  input: "text" | "voice";
  answers?: Answers;
  /** Type id of a running timer for the same child. */
  activeTimer?: string | null;
};

const MINUTE = 60_000;
const round = (value: number, digits = 2) => Math.round(value * 10 ** digits) / 10 ** digits;

function at(base: Date, dayOffset: number, hour: number, minute: number) {
  const date = new Date(base);
  date.setDate(date.getDate() + dayOffset);
  date.setHours(hour, minute, 0, 0);
  return date;
}

/** Latest local time not after `limit` that matches the spoken clock. */
export function resolveClock(clock: Clock, limit: Date) {
  const hour = clock.hour % 24;
  const hours =
    clock.period === "am"
      ? [hour === 12 ? 0 : hour]
      : clock.period === "pm"
        ? [hour < 12 ? hour + 12 : hour]
        : hour >= 1 && hour < 12
          ? [hour, hour + 12]
          : [hour];
  const candidates = [0, -1]
    .flatMap((day) => hours.map((h) => at(limit, day, h, clock.minute)))
    .filter((date) => date.getTime() <= limit.getTime())
    .sort((a, b) => b.getTime() - a.getTime());
  return { date: candidates[0], ambiguous: clock.period === null && hours.length > 1 };
}

const pick = (intent: RecordIntent, role: Quantity["role"]) => intent.quantities.find((q) => q.role === role);
const hasOption = (field: Field | undefined, option: string) =>
  field?.kind === "choice" && field.options.split(",").map((v) => v.trim()).includes(option);

function fieldOf(type: RecordType, id: string, kind: Field["kind"], unit?: string) {
  const field = type.fields.find((f) => f.id === id);
  if (!field || field.kind !== kind || (unit !== undefined && field.unit !== unit)) return null;
  return field;
}

function toMillilitres(quantity: Quantity) {
  return quantity.unit === "oz" ? round(quantity.value * 29.5735, 0) : quantity.value;
}

function toKilograms(value: number, unit: string) {
  if (unit === "斤") return round(value / 2);
  if (unit === "lb") return round(value * 0.45359237);
  if (unit === "g") return round(value / 1000, 3);
  return round(value);
}

const clockLabel = (date: Date) => localDateTime(date).replace("T", " ");

export function buildDraft(intent: RecordIntent, context: DraftContext): DraftOutcome {
  const { now, types } = context;
  if (intent.kind === "unknown") return { status: "unsupported", reason: "unknown" };
  if (intent.kind === "appointment") return { status: "unsupported", reason: "appointment" };
  const type = types.find((t) => t.id === intent.kind);
  if (!type) return { status: "unsupported", reason: "type-changed" };
  const hints: Hint[] = [];
  const values: Values = {};
  const changed = (): DraftOutcome => ({ status: "unsupported", reason: "type-changed" });

  // Time: spoken clock, else the submission anchor.
  let start = now;
  let end: Date | null = null;
  if (intent.clock) {
    const limit = intent.endClock ? resolveClock(intent.endClock, now).date : now;
    if (!limit) return { status: "unsupported", reason: "future-time" };
    const resolved = resolveClock(intent.clock, limit);
    if (!resolved.date) return { status: "unsupported", reason: "future-time" };
    start = resolved.date;
    if (intent.endClock) end = limit;
    if (resolved.ambiguous) hints.push({ key: "Read the time as {time}. Check it before saving.", params: { time: clockLabel(start) } });
  }
  if (intent.untilNow && intent.clock) end = now;

  if (intent.kind === "feed") {
    const method = type.fields.find((f) => f.id === "method");
    const option = intent.feedMethod ?? "Bottle";
    if (!hasOption(method, option)) return changed();
    values.method = option;
    const prepared = pick(intent, "prepared");
    const remaining = pick(intent, "remaining");
    const amount = pick(intent, "amount");
    const total = prepared && remaining ? null : (amount ?? prepared);
    if (prepared && remaining) {
      const made = toMillilitres(prepared);
      const left = toMillilitres(remaining);
      if (left > made) return { status: "unsupported", reason: "remaining-exceeds" };
      if (!fieldOf(type, "amount", "measure", "mL")) return changed();
      values.amount = round(made - left);
      hints.push({ key: "{prepared} mL prepared − {remaining} mL left.", params: { prepared: made, remaining: left } });
    } else if (total) {
      if (!fieldOf(type, "amount", "measure", "mL")) return changed();
      values.amount = toMillilitres(total);
    }
    const duration = pick(intent, "duration");
    if (duration && fieldOf(type, "duration", "timer")) values.duration = duration.value;
    if (!intent.feedMethod) hints.push({ key: "Saved as a bottle feed by default." });
  }

  if (intent.kind === "diaper") {
    const kind = type.fields.find((f) => f.id === "kind");
    const { poop = false, pee = false } = intent.diaper ?? {};
    const option = poop && pee ? "Mixed" : poop ? "Dirty" : pee ? "Wet" : null;
    if (option) {
      if (!hasOption(kind, option)) return changed();
      values.kind = option;
    }
  }

  if (intent.kind === "sleep") {
    const duration = pick(intent, "duration");
    const minutes = duration ? duration.value : end ? Math.round((end.getTime() - start.getTime()) / MINUTE) : null;
    if (minutes !== null) {
      if (!fieldOf(type, "duration", "timer")) return changed();
      values.duration = minutes;
      if (end && !duration)
        hints.push({ key: "{start} to {end}, {minutes} min.", params: { start: clockLabel(start).slice(11), end: clockLabel(end).slice(11), minutes } });
      if (duration && !intent.clock) {
        start = new Date(now.getTime() - minutes * MINUTE);
        hints.push({ key: "Start time counted back from now." });
      }
    }
    if (intent.sleepKind) {
      if (!hasOption(type.fields.find((f) => f.id === "kind"), intent.sleepKind)) return changed();
      values.kind = intent.sleepKind;
    }
    if (context.activeTimer === "sleep") hints.push({ key: "A sleep timer is running. Finish it from the timer to avoid a duplicate." });
  }

  if (intent.kind === "growth") {
    const target = intent.name === "height" ? "height" : "weight";
    const before = pick(intent, "before");
    const after = pick(intent, "after");
    const amount = pick(intent, "amount");
    const raw = before && after ? before.value - after.value : amount?.value;
    if (raw !== undefined) {
      if (raw <= 0) return { status: "unsupported", reason: "remaining-exceeds" };
      if (target === "height") {
        if (!fieldOf(type, "height", "measure", "cm")) return changed();
        values.height = round(raw, 1);
      } else {
        if (!fieldOf(type, "weight", "measure", "kg")) return changed();
        const unit = (before ?? amount)?.unit ?? context.answers?.weightUnit;
        if (!unit) return { status: "question", question: "weight-unit", hints };
        values.weight = toKilograms(raw, unit);
        if (before && after)
          hints.push({ key: "{before} − {after} = {result} {unit}.", params: { before: before.value, after: after.value, result: round(raw), unit } });
        if (unit !== "kg") hints.push({ key: "Converted to {value} kg.", params: { value: values.weight } });
      }
    }
  }

  if (intent.kind === "vaccine") {
    if (intent.name) {
      if (!fieldOf(type, "vaccine", "text")) return changed();
      values.vaccine = intent.name;
    } else hints.push({ key: "Which vaccine was it?" });
    if (fieldOf(type, "date", "date")) values.date = localDateTime(start).slice(0, 10);
  }

  return {
    status: "draft",
    type,
    hints,
    draft: {
      values,
      time: localDateTime(start),
      note: intent.note ?? "",
      source: { format: "assistant", data: { requestId: context.requestId, input: context.input } },
    },
  };
}
