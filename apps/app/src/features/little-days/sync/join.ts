import { childSchema, defaultTypes, emptyWorkspace, recordSchema, type Workspace } from "../domain/model";
import { canonical, emptyState, materialize, mergeStates, trackChanges } from "./engine";
import type { SyncState } from "./schema";

export type CloudChild = { id: string; name: string; birthday: string; records: number };
/** `targets[localChildId]` is a cloud child id; empty or missing keeps the local child as a new profile. */
export type JoinChoice = { mode: "merge"; targets: Record<string, string> } | { mode: "replace" };

export function combineRemote(snapshots: SyncState[]): SyncState {
  return snapshots.reduce((state, next) => mergeStates(state, next), emptyState());
}

/** Reads the first version of each entry so conflicted cloud state can still be previewed. */
export function cloudChildren(remote: SyncState): CloudChild[] {
  const counts = new Map<string, number>();
  for (const entry of remote.entries) {
    if (entry.collection !== "records") continue;
    const record = recordSchema.safeParse(entry.versions[0].value);
    if (record.success) counts.set(record.data.child, (counts.get(record.data.child) ?? 0) + 1);
  }
  return remote.entries.flatMap(entry => {
    if (entry.collection !== "children") return [];
    const child = childSchema.safeParse(entry.versions[0].value);
    return child.success ? [{ id: child.data.id, name: child.data.name, birthday: child.data.birthday, records: counts.get(child.data.id) ?? 0 }] : [];
  });
}

export function defaultTargets(local: Workspace, cloud: CloudChild[]): Record<string, string> {
  const taken = new Set<string>();
  const targets: Record<string, string> = {};
  for (const child of local.children) if (cloud.some(c => c.id === child.id)) { targets[child.id] = child.id; taken.add(child.id); }
  for (const child of local.children) {
    if (child.id in targets) continue;
    const match = cloud.find(c => !taken.has(c.id) && c.name.trim() === child.name.trim() && c.birthday === child.birthday);
    targets[child.id] = match?.id ?? "";
    if (match) taken.add(match.id);
  }
  return targets;
}

export function isFreshWorkspace(local: Workspace) {
  return !local.children.length && !local.records.length && !local.supplies.length;
}

function materializeOrKeep(base: Workspace, state: SyncState): Workspace {
  try { return materialize(base, state); }
  catch { return { ...base, sync: state }; }
}

export function planCloudJoin(local: Workspace, remote: SyncState, actor: string, choice: JoinChoice): { workspace: Workspace; state: SyncState } {
  if (choice.mode === "replace") {
    return { state: remote, workspace: materializeOrKeep({ ...emptyWorkspace(), session: null }, remote) };
  }
  const cloud = new Set(cloudChildren(remote).map(c => c.id));
  const used = new Set<string>();
  const targets = new Map<string, string>();
  for (const child of local.children) {
    const target = choice.targets[child.id] ?? "";
    if (!target) continue;
    if (!cloud.has(target) || used.has(target)) throw Error("Choose a different cloud child for each local child.");
    used.add(target); targets.set(child.id, target);
  }
  const mapped = structuredClone(local);
  mapped.children = mapped.children.filter(c => !targets.has(c.id) || targets.get(c.id) === c.id);
  mapped.records = mapped.records.map(r => ({ ...r, child: targets.get(r.child) ?? r.child }));
  mapped.child = targets.get(local.child) ?? local.child;
  // Unchanged built-in types defer to the cloud so a customized cloud copy is not reported as a conflict.
  const defaults = new Map(defaultTypes().map(t => [t.id, canonical(t)]));
  const remoteTypes = new Set(remote.entries.filter(e => e.collection === "types").map(e => e.id));
  const remoteChildren = new Set(remote.entries.filter(e => e.collection === "children").map(e => e.id));
  // A merged child that shares the cloud id keeps the cloud profile, so it is not written locally either.
  const tracked = {
    ...mapped,
    types: mapped.types.filter(t => !(remoteTypes.has(t.id) && defaults.get(t.id) === canonical(t))),
    children: mapped.children.filter(c => !(targets.get(c.id) === c.id && remoteChildren.has(c.id))),
  };
  const state = mergeStates(remote, trackChanges(null, tracked as Workspace, actor));
  const base = { ...mapped, children: mapped.children.filter(c => !targets.has(c.id)) };
  return { state, workspace: materializeOrKeep(base, state) };
}
