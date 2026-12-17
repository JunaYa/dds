import { z } from "zod";
import { localDateTime, pumpType, PUMP_TYPE_ID, type CareRecord, type RecordType, type Workspace } from "../domain/model";
import { finishedSessionRecord, pauseOrResumeSession, switchNursingSide } from "../domain/nursing";

/**
 * Actions queued by home-screen widgets and Live Activity buttons while the app may not be running.
 * Every action is idempotent so a crash between applying and dismissing it is harmless.
 */
const base = { id: z.uuid(), at: z.number().int().positive() };
const side = z.enum(["left", "right"]);
export const feedingActionSchema = z.discriminatedUnion("kind", [
  z.object({ ...base, kind: z.literal("startNursing"), child: z.string().min(1), side: side.optional() }),
  z.object({ ...base, kind: z.literal("switchSide"), side }),
  z.object({ ...base, kind: z.literal("pause") }),
  z.object({ ...base, kind: z.literal("resume") }),
  z.object({ ...base, kind: z.literal("finish") }),
  z.object({ ...base, kind: z.literal("bottle"), child: z.string().min(1) }),
  z.object({ ...base, kind: z.literal("pump"), child: z.string().min(1) }),
]);
export type FeedingAction = z.infer<typeof feedingActionSchema>;

export { PUMP_TYPE_ID } from "../domain/model";
const CALI_PUMP_TYPE_ID = "cali-pump";
const widgetSource = (id: string) => ({ format: "widget", data: { requestId: id } });
const amountField = (type: RecordType | undefined) => type?.fields.find(f => f.id === "amount" && f.kind === "measure");
const bottleMethod = (type: RecordType | undefined) => type?.fields.find(f => f.id === "method" && f.kind === "choice" && f.options.split(",").some(o => o.trim() === "Bottle"));
const findPumpType = (ws: Workspace) => ws.types.find(t => t.id === PUMP_TYPE_ID) ?? ws.types.find(t => t.id === CALI_PUMP_TYPE_ID);

function latest(records: CareRecord[], match: (record: CareRecord) => boolean) {
  let found: CareRecord | undefined;
  for (const record of records) if (match(record) && (!found || record.time > found.time)) found = record;
  return found;
}
const isBottle = (r: CareRecord) => r.type === "feed" && r.values.method === "Bottle";
const isNursing = (r: CareRecord) => r.type === "feed" && (!!r.nursing || r.values.method === "Nursing");
const isPump = (r: CareRecord) => r.type === PUMP_TYPE_ID || r.type === CALI_PUMP_TYPE_ID;
const numeric = (record: CareRecord | undefined) => typeof record?.values.amount === "number" ? record.values.amount : undefined;

function quickRecord(ws: Workspace, action: Extract<FeedingAction, { kind: "bottle" | "pump" }>): Workspace {
  if (ws.records.some(r => r.source?.format === "widget" && r.source.data.requestId === action.id)) return ws;
  const child = action.child;
  if (action.kind === "bottle") {
    const type = ws.types.find(t => t.id === "feed");
    const method = bottleMethod(type);
    if (!type || !method) return ws;
    const amount = amountField(type) && numeric(latest(ws.records, r => r.child === child && isBottle(r) && typeof r.values.amount === "number"));
    const record: CareRecord = { id: crypto.randomUUID(), child, type: type.id, time: localDateTime(new Date(action.at)), note: "",
      values: { [method.id]: "Bottle", ...(amount !== undefined && { amount }) }, source: widgetSource(action.id) };
    return { ...ws, records: [record, ...ws.records] };
  }
  const existing = findPumpType(ws);
  const type = existing ?? pumpType();
  const amount = amountField(type) && numeric(latest(ws.records, r => r.child === child && r.type === type.id && typeof r.values.amount === "number"));
  const record: CareRecord = { id: crypto.randomUUID(), child, type: type.id, time: localDateTime(new Date(action.at)), note: "",
    values: amount !== undefined ? { amount } : {}, source: widgetSource(action.id) };
  return { ...ws, types: existing ? ws.types : [...ws.types, type], records: [record, ...ws.records] };
}

export function applyFeedingAction(ws: Workspace, action: FeedingAction): Workspace {
  const session = ws.session;
  switch (action.kind) {
    case "startNursing": {
      const feed = ws.types.find(t => t.id === "feed");
      if (session || !ws.children.some(c => c.id === action.child) || !feed?.fields.some(f => f.kind === "timer")) return ws;
      return { ...ws, session: {
        type: feed.id, child: action.child, started: action.at, elapsed: 0, time: localDateTime(new Date(action.at)),
        nursing: { side: action.side ?? "left", startedAt: new Date(action.at).toISOString(), left: 0, right: 0 },
      } };
    }
    case "switchSide":
      return session?.nursing && session.nursing.side !== action.side ? { ...ws, session: switchNursingSide(session, action.side, action.at) } : ws;
    case "pause":
      return session && session.started !== null ? { ...ws, session: pauseOrResumeSession(session, action.at) } : ws;
    case "resume":
      return session && session.started === null ? { ...ws, session: pauseOrResumeSession(session, action.at) } : ws;
    case "finish":
      if (!session) return ws;
      return { ...ws, session: null, records: [finishedSessionRecord(ws, Math.max(action.at, session.started ?? 0), { source: widgetSource(action.id) }), ...ws.records] };
    case "bottle":
    case "pump":
      return ws.children.some(c => c.id === action.child) ? quickRecord(ws, action) : ws;
  }
}

type Latest = { time: number; amount?: number };
export type FeedingSnapshot = {
  children: Record<string, { nursing?: Latest & { left?: number; right?: number }; bottle?: Latest; pump?: Latest }>;
  session: { child: string; side: "left" | "right"; left: number; right: number; started: number | null } | null;
  /** A non-nursing timer is running, so nursing cannot start until it finishes. */
  otherTimer: boolean;
};
const seconds = (record: CareRecord) => Date.parse(record.time) / 1000;
const summary = (record: CareRecord | undefined): Latest | undefined => record && { time: seconds(record), ...(numeric(record) !== undefined && { amount: numeric(record) }) };

/** What widgets show: the latest nursing, bottle and pumping record per child and the running nursing timer. */
export function feedingSnapshot(ws: Workspace): FeedingSnapshot {
  const children: FeedingSnapshot["children"] = {};
  for (const child of ws.children) {
    const own = ws.records.filter(r => r.child === child.id);
    const nursing = latest(own, isNursing);
    children[child.id] = {
      ...(nursing && { nursing: { time: seconds(nursing), ...(nursing.nursing && { left: nursing.nursing.leftSeconds, right: nursing.nursing.rightSeconds }) } }),
      ...(summary(latest(own, isBottle)) && { bottle: summary(latest(own, isBottle)) }),
      ...(summary(latest(own, isPump)) && { pump: summary(latest(own, isPump)) }),
    };
  }
  const s = ws.session;
  return {
    children,
    session: s?.nursing ? { child: s.child, side: s.nursing.side, left: s.nursing.left, right: s.nursing.right, started: s.started } : null,
    otherTimer: !!s && !s.nursing,
  };
}
