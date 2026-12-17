import { expect, it } from "vitest";
import { defaultTypes, emptyWorkspace, workspaceSchema, type Workspace } from "../domain/model";
import { conflicts, emptyState, mergeStates, trackChanges } from "./engine";
import { cloudChildren, combineRemote, defaultTargets, isFreshWorkspace, planCloudJoin } from "./join";

const cloudActor = "10000000-0000-4000-8000-000000000001";
const otherActor = "10000000-0000-4000-8000-000000000002";
const actor = "10000000-0000-4000-8000-000000000003";

function cloudWorkspace(): Workspace {
  return {
    ...emptyWorkspace(),
    children: [{ id: "c", name: "Cloud", birthday: "2026-01-01" }],
    child: "c",
    records: [{ id: "r-cloud", child: "c", type: "feed", time: "2026-10-01T12:00", values: {}, note: "" }],
  };
}
function localWorkspace(): Workspace {
  return {
    ...emptyWorkspace(),
    children: [{ id: "a", name: "Local", birthday: "2026-02-02" }, { id: "b", name: "Second", birthday: "2026-03-03" }],
    child: "a",
    records: [
      { id: "r1", child: "a", type: "feed", time: "2026-10-02T12:00", values: {}, note: "" },
      { id: "r2", child: "a", type: "feed", time: "2026-10-03T12:00", values: {}, note: "" },
    ],
  };
}
const remote = () => trackChanges(null, cloudWorkspace(), cloudActor);

it("merges a local child into the chosen cloud child", () => {
  const local = { ...localWorkspace(), children: [localWorkspace().children[0]] };
  const { workspace, state } = planCloudJoin(local, remote(), actor, { mode: "merge", targets: { a: "c" } });
  expect(workspace.children.map(c => c.id)).toEqual(["c"]);
  expect(workspace.children[0].name).toBe("Cloud");
  const moved = workspace.records.filter(r => r.id === "r1" || r.id === "r2");
  expect(moved).toHaveLength(2);
  expect(moved.every(r => r.child === "c")).toBe(true);
  expect(state.entries.some(e => e.collection === "children" && e.id === "a")).toBe(false);
  expect(workspace.child).toBe("c");
  expect(workspace.sync).toEqual(state);
});

it("keeps a local child as a new profile", () => {
  const { workspace } = planCloudJoin(localWorkspace(), remote(), actor, { mode: "merge", targets: {} });
  expect(workspace.children.map(c => c.id).sort()).toEqual(["a", "b", "c"]);
  expect(workspace.records).toHaveLength(3);
});

it("rejects two local children merged into one cloud child", () => {
  expect(() => planCloudJoin(localWorkspace(), remote(), actor, { mode: "merge", targets: { a: "c", b: "c" } })).toThrow();
});

it("rejects a target that is not a cloud child", () => {
  expect(() => planCloudJoin(localWorkspace(), remote(), actor, { mode: "merge", targets: { a: "zzz" } })).toThrow();
});

it("keeps cloud-customized default types", () => {
  const cloud = cloudWorkspace();
  cloud.types = cloud.types.map((t, i) => i === 0 ? { ...t, name: "Custom" } : t);
  const first = cloud.types[0].id;
  const { workspace, state } = planCloudJoin(localWorkspace(), trackChanges(null, cloud, cloudActor), actor, { mode: "merge", targets: { a: "c" } });
  expect(conflicts(state)).toHaveLength(0);
  expect(workspace.types.find(t => t.id === first)!.name).toBe("Custom");
});

it("replace adopts cloud data only", () => {
  const { workspace, state } = planCloudJoin(localWorkspace(), remote(), actor, { mode: "replace" });
  expect(workspace.children).toEqual(cloudWorkspace().children);
  expect(workspace.records).toEqual(cloudWorkspace().records);
  expect(Object.keys(state.clock)).not.toContain(actor);
  expect(workspace.session).toBeNull();
});

it("defaultTargets prefers same id, then name and birthday", () => {
  const local: Workspace = { ...emptyWorkspace(), child: "c", children: [
    { id: "c", name: "Same", birthday: "2025-01-01" },
    { id: "x", name: " Mia ", birthday: "2026-01-01" },
    { id: "y", name: "Mia", birthday: "2026-05-05" },
  ] };
  const cloud = [
    { id: "c", name: "Same", birthday: "2025-01-01", records: 0 },
    { id: "m", name: "Mia", birthday: "2026-01-01", records: 0 },
  ];
  expect(defaultTargets(local, cloud)).toEqual({ c: "c", x: "m", y: "" });
});

it("lists cloud children from conflicted state", () => {
  const base = cloudWorkspace();
  const state = trackChanges(null, base, cloudActor);
  const left = structuredClone(base); left.children[0].name = "Left";
  const right = structuredClone(base); right.children[0].name = "Right";
  const merged = mergeStates(trackChanges(base, left, cloudActor, state), trackChanges(base, right, otherActor, state));
  expect(conflicts(merged).length).toBeGreaterThan(0);
  const children = cloudChildren(merged);
  expect(children).toHaveLength(1);
  expect(children[0]).toMatchObject({ id: "c", records: 1 });
});

it("combineRemote of nothing is empty", () => {
  expect(combineRemote([])).toEqual(emptyState());
  expect(cloudChildren(combineRemote([remote()]))).toEqual([{ id: "c", name: "Cloud", birthday: "2026-01-01", records: 1 }]);
});

it("detects a fresh workspace", () => {
  expect(isFreshWorkspace(emptyWorkspace())).toBe(true);
  expect(isFreshWorkspace({ ...emptyWorkspace(), types: defaultTypes() })).toBe(true);
  expect(isFreshWorkspace(localWorkspace())).toBe(false);
});

function conflictedCloud() {
  const base = cloudWorkspace();
  const state = trackChanges(null, base, cloudActor);
  const left = structuredClone(base); left.children[0].name = "Left";
  const right = structuredClone(base); right.children[0].name = "Right";
  return mergeStates(trackChanges(base, left, cloudActor, state), trackChanges(base, right, otherActor, state));
}

it("merge join against a conflicted cloud yields a valid workspace with cloud data", () => {
  const local = { ...localWorkspace(), children: [localWorkspace().children[0]] };
  const { workspace, state } = planCloudJoin(local, conflictedCloud(), actor, { mode: "merge", targets: { a: "c" } });
  expect(workspaceSchema.safeParse(workspace).success).toBe(true);
  expect(workspace.children.map(c => c.id)).toEqual(["c"]);
  expect(workspace.records.map(r => r.id).sort()).toEqual(["r-cloud", "r1", "r2"]);
  expect(conflicts(state).length).toBeGreaterThan(0);
});

it("replace against a conflicted cloud still shows cloud data", () => {
  const { workspace } = planCloudJoin(localWorkspace(), conflictedCloud(), actor, { mode: "replace" });
  expect(workspaceSchema.safeParse(workspace).success).toBe(true);
  expect(workspace.children.map(c => c.id)).toEqual(["c"]);
  expect(workspace.records.map(r => r.id)).toEqual(["r-cloud"]);
});

it("keeps the local type when local records do not fit the customized cloud type", () => {
  const cloud = { ...cloudWorkspace(), records: [] };
  const feed = cloud.types.find(t => t.id === "feed")!;
  cloud.types = cloud.types.map(t => t.id === "feed" ? { ...t, fields: feed.fields.filter(f => f.id !== "amount") } : t);
  const local = localWorkspace();
  local.records = local.records.map(r => ({ ...r, values: { amount: 120 } }));
  const { workspace, state } = planCloudJoin(local, trackChanges(null, cloud, cloudActor), actor, { mode: "merge", targets: { a: "c" } });
  expect(workspaceSchema.safeParse(workspace).success).toBe(true);
  expect(conflicts(state).some(e => e.collection === "types" && e.id === "feed")).toBe(true);
  expect(workspace.types.find(t => t.id === "feed")!.fields.some(f => f.id === "amount")).toBe(true);
});

it("rejoining the same account keeps this device's causal history", () => {
  const local = cloudWorkspace();
  local.sync = trackChanges(null, local, actor);
  const elsewhere = { ...structuredClone(local), records: [] };
  const remote = trackChanges(local, elsewhere, otherActor, local.sync);
  const { workspace, state } = planCloudJoin(local, remote, actor, { mode: "merge", targets: { c: "c" } }, { history: true });
  expect(conflicts(state)).toHaveLength(0);
  expect(workspace.records).toHaveLength(0);
});

it("keeps a same-id child as a separate profile", () => {
  const local: Workspace = { ...cloudWorkspace(), records: [{ id: "r-local", child: "c", type: "feed", time: "2026-10-05T12:00", values: {}, note: "" }] };
  const { workspace, state } = planCloudJoin(local, remote(), actor, { mode: "merge", targets: { c: "" } });
  expect(conflicts(state)).toHaveLength(0);
  expect(workspace.children).toHaveLength(2);
  const copy = workspace.children.find(c => c.id !== "c")!;
  expect(workspace.records.find(r => r.id === "r-local")!.child).toBe(copy.id);
});

it("a workspace with customized types is not fresh", () => {
  const custom = emptyWorkspace();
  custom.types = custom.types.map((t, i) => i === 0 ? { ...t, name: "Custom" } : t);
  expect(isFreshWorkspace(custom)).toBe(false);
});
