import { z } from "zod";

/**
 * Versioned record intent. Any interpreter (the local parser today, a model
 * provider later) only describes what the parent said: raw clock phrases,
 * numbers with roles and explicit units. The app resolves dates, arithmetic,
 * units, child ownership and field mapping in `draft.ts`.
 */
const clockSchema = z.object({
  hour: z.number().int().min(0).max(24),
  minute: z.number().int().min(0).max(59),
  /** Explicit part of day when the user said one (上午/下午/am/pm). */
  period: z.enum(["am", "pm"]).nullable(),
});
const quantitySchema = z.object({
  role: z.enum(["amount", "prepared", "remaining", "before", "after", "duration"]),
  value: z.number().finite().nonnegative(),
  unit: z.string().nullable(),
});

export const recordIntentSchema = z.object({
  version: z.literal(1),
  kind: z.enum(["feed", "diaper", "sleep", "growth", "vaccine", "appointment", "unknown"]),
  clock: clockSchema.nullable(),
  /** End of a range such as 「9 点睡到 11 点」. */
  endClock: clockSchema.nullable(),
  /** The event runs from `clock` until the moment the text was submitted. */
  untilNow: z.boolean(),
  quantities: z.array(quantitySchema),
  feedMethod: z.enum(["Bottle", "Nursing", "Solids"]).nullable(),
  diaper: z.object({ poop: z.boolean(), pee: z.boolean() }).nullable(),
  sleepKind: z.enum(["Nap", "Night sleep"]).nullable(),
  name: z.string().nullable(),
  /** User's own description worth keeping as the caregiver note. */
  note: z.string().nullable(),
});

export type RecordIntent = z.infer<typeof recordIntentSchema>;
export type Quantity = RecordIntent["quantities"][number];
export type Clock = NonNullable<RecordIntent["clock"]>;

export function emptyIntent(kind: RecordIntent["kind"] = "unknown"): RecordIntent {
  return {
    version: 1,
    kind,
    clock: null,
    endClock: null,
    untilNow: false,
    quantities: [],
    feedMethod: null,
    diaper: null,
    sleepKind: null,
    name: null,
    note: null,
  };
}
