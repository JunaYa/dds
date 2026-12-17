import { expect, it } from "vitest";
import { emptyWorkspace, workspaceSchema, type Workspace } from "../domain/model";
import { applyFeedingAction, feedingActionSchema, feedingSnapshot, PUMP_TYPE_ID, type FeedingAction } from "./feeding";

const t0 = Date.parse("2026-12-17T08:00:00Z");
const min = 60_000;
function base(): Workspace {
  return { ...emptyWorkspace(), children: [{ id: "kid", name: "Kid", birthday: "2026-01-01" }], child: "kid" };
}
let n = 0;
const act = (action: Record<string, unknown>) => feedingActionSchema.parse({ id: `10000000-0000-4000-8000-${String(++n).padStart(12, "0")}`, ...action }) as FeedingAction;
const run = (ws: Workspace, ...actions: FeedingAction[]) => actions.reduce(applyFeedingAction, ws);

it("starts, switches sides, pauses and finishes a nursing timer from widget actions", () => {
  const ws = run(base(),
    act({ kind: "startNursing", child: "kid", at: t0 }),
    act({ kind: "switchSide", side: "right", at: t0 + 5 * min }),
    act({ kind: "pause", at: t0 + 8 * min }),
    act({ kind: "resume", at: t0 + 20 * min }),
    act({ kind: "finish", at: t0 + 22 * min }));
  expect(ws.session).toBeNull();
  expect(ws.records).toHaveLength(1);
  const record = ws.records[0];
  expect(record.nursing).toMatchObject({ leftSeconds: 300, rightSeconds: 300 });
  expect(record.values).toMatchObject({ method: "Nursing", duration: 10 });
  expect(record.source).toMatchObject({ format: "widget" });
  expect(workspaceSchema.safeParse(ws).success).toBe(true);
});

it("replaying the same actions changes nothing", () => {
  const start = act({ kind: "startNursing", child: "kid", at: t0 });
  const right = act({ kind: "switchSide", side: "right", at: t0 + min });
  const pause = act({ kind: "pause", at: t0 + 2 * min });
  const once = run(base(), start, right, pause);
  expect(run(once, start, right, pause)).toEqual(once);
  const finish = act({ kind: "finish", at: t0 + 3 * min });
  const done = run(once, finish);
  expect(run(done, finish)).toEqual(done);
  const bottle = act({ kind: "bottle", child: "kid", at: t0 });
  const fed = run(base(), bottle);
  expect(run(fed, bottle).records).toHaveLength(1);
});

it("does not start a second timer while one runs", () => {
  const ws = run(base(), act({ kind: "startNursing", child: "kid", at: t0 }));
  expect(run(ws, act({ kind: "startNursing", child: "kid", at: t0 + min }))).toEqual(ws);
});

it("records a bottle feed with the last bottle amount", () => {
  const ws = base();
  ws.records = [
    { id: "old", child: "kid", type: "feed", time: "2026-12-16T08:00", values: { method: "Bottle", amount: 90 }, note: "" },
    { id: "older", child: "kid", type: "feed", time: "2026-12-15T08:00", values: { method: "Bottle", amount: 60 }, note: "" },
    { id: "nurse", child: "kid", type: "feed", time: "2026-12-16T09:00", values: { method: "Nursing", duration: 10 }, note: "" },
  ];
  const next = applyFeedingAction(ws, act({ kind: "bottle", child: "kid", at: t0 }));
  expect(next.records).toHaveLength(4);
  expect(next.records[0].values).toEqual({ method: "Bottle", amount: 90 });
  expect(workspaceSchema.safeParse(next).success).toBe(true);
});

it("records a bottle feed without an amount when none is known", () => {
  const next = applyFeedingAction(base(), act({ kind: "bottle", child: "kid", at: t0 }));
  expect(next.records[0].values).toEqual({ method: "Bottle" });
});

it("adds the built-in pumping type when needed and reuses the last amount", () => {
  const first = applyFeedingAction(base(), act({ kind: "pump", child: "kid", at: t0 }));
  expect(first.types.some(t => t.id === PUMP_TYPE_ID)).toBe(true);
  expect(first.records[0]).toMatchObject({ type: PUMP_TYPE_ID, values: {} });
  first.records[0].values = { amount: 120 };
  const second = applyFeedingAction(first, act({ kind: "pump", child: "kid", at: t0 + min }));
  expect(second.types.filter(t => t.id === PUMP_TYPE_ID)).toHaveLength(1);
  expect(second.records[0].values).toEqual({ amount: 120 });
  expect(workspaceSchema.safeParse(second).success).toBe(true);
});

it("uses an imported Cali pumping type when present", () => {
  const ws = base();
  ws.types = [...ws.types, { id: "cali-pump", name: "Pumping", icon: "bottle", description: "", fields: [{ id: "amount", kind: "measure", label: "Total", unit: "mL", options: "" }] }];
  const next = applyFeedingAction(ws, act({ kind: "pump", child: "kid", at: t0 }));
  expect(next.records[0].type).toBe("cali-pump");
  expect(next.types.some(t => t.id === PUMP_TYPE_ID)).toBe(false);
});

it("ignores actions for an unknown child", () => {
  const ws = base();
  expect(applyFeedingAction(ws, act({ kind: "startNursing", child: "ghost", at: t0 }))).toEqual(ws);
  expect(applyFeedingAction(ws, act({ kind: "bottle", child: "ghost", at: t0 }))).toEqual(ws);
});

it("rejects malformed actions", () => {
  expect(feedingActionSchema.safeParse({ id: "x", kind: "startNursing", child: "kid", at: t0 }).success).toBe(false);
  expect(feedingActionSchema.safeParse({ id: "10000000-0000-4000-8000-000000000001", kind: "switchSide", side: "up", at: t0 }).success).toBe(false);
});

it("summarizes the latest feeding state and the running nursing timer", () => {
  const ws = run(base(),
    act({ kind: "bottle", child: "kid", at: t0 }),
    act({ kind: "startNursing", child: "kid", at: t0 + 30 * min }),
    act({ kind: "switchSide", side: "right", at: t0 + 35 * min }));
  ws.records[0].values = { method: "Bottle", amount: 100 };
  const snapshot = feedingSnapshot(ws);
  expect(snapshot.children.kid.bottle).toEqual({ time: Date.parse(ws.records[0].time) / 1000, amount: 100 });
  expect(snapshot.session).toEqual({ child: "kid", side: "right", left: 300, right: 0, started: t0 + 35 * min });
});

it("tells widgets when a non-nursing timer blocks starting to nurse", () => {
  const ws = base();
  ws.session = { type: "sleep", child: "kid", started: t0, elapsed: 0, time: "2026-12-17T08:00" };
  expect(feedingSnapshot(ws)).toMatchObject({ session: null, otherTimer: true });
  expect(applyFeedingAction(ws, act({ kind: "startNursing", child: "kid", at: t0 }))).toEqual(ws);
  expect(feedingSnapshot(base()).otherTimer).toBe(false);
});
