import { childSchema, defaultTypes, emptyWorkspace, recordSchema, typeSchema, workspaceSchema, type CareRecord, type RecordType, type Workspace } from "../domain/model";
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
  return !local.children.length && !local.records.length && !local.supplies.length && canonical(local.types) === canonical(defaultTypes());
}

/**
 * Shows the merged data even when it still has conflicts, preferring `prefer`'s versions and
 * otherwise the first one, so the existing conflict review starts from real cloud data.
 */
function visible(base: Workspace, state: SyncState, prefer?: string): Workspace {
  try { return materialize(base, state); } catch { /* show one version per entry below */ }
  const picked = { ...state, entries: state.entries.map(e => ({ ...e, versions: [e.versions.find(v => v.device === prefer) ?? e.versions[0]] })) };
  try { return { ...materialize(base, picked), sync: state }; }
  catch { throw Error("Cloud data has changes that need review on another device first."); }
}

function fitsType(type: RecordType, records: CareRecord[]) {
  const child = { id: "check", name: "check", birthday: "2026-01-01" };
  return workspaceSchema.safeParse({ ...emptyWorkspace(), children: [child], child: child.id, types: [type], records: records.map(r => ({ ...r, child: child.id })) }).success;
}

export type JoinOptions = { /** Reuse this device's existing sync history for the same account. */ history?: boolean };

export function planCloudJoin(local: Workspace, remote: SyncState, actor: string, choice: JoinChoice, options: JoinOptions = {}): { workspace: Workspace; state: SyncState } {
  if (choice.mode === "replace") {
    return { state: remote, workspace: visible({ ...emptyWorkspace(), session: null }, remote) };
  }
  const history = options.history && local.sync ? local.sync : null;
  const cloud = new Set(cloudChildren(remote).map(c => c.id));
  const used = new Set<string>();
  const merged = new Map<string, string>();
  const renamed = new Map<string, string>();
  for (const child of local.children) {
    const target = choice.targets[child.id] ?? "";
    if (!target) {
      // Keeping a child that shares a cloud id as new needs its own id, or it would conflict with the cloud profile.
      if (cloud.has(child.id) && !history) renamed.set(child.id, crypto.randomUUID());
      continue;
    }
    if (!cloud.has(target) || used.has(target)) throw Error("Choose a different cloud child for each local child.");
    used.add(target); merged.set(child.id, target);
  }
  const remap = (id: string) => merged.get(id) ?? renamed.get(id) ?? id;
  const mapped = structuredClone(local);
  mapped.children = mapped.children
    .filter(c => !merged.has(c.id) || merged.get(c.id) === c.id)
    .map(c => ({ ...c, id: remap(c.id) }));
  mapped.records = mapped.records.map(r => ({ ...r, child: remap(r.child) }));
  mapped.child = local.child ? remap(local.child) : local.child;
  if (mapped.session) mapped.session = { ...mapped.session, child: remap(mapped.session.child) };
  delete mapped.sync;

  let state: SyncState;
  if (history) {
    const { sync: _sync, ...before } = local;
    state = trackChanges(before as Workspace, mapped, actor, mergeStates(remote, history));
  } else {
    // Unchanged built-in types defer to the cloud when local records still fit the cloud copy,
    // so a customized cloud type is not reported as a conflict.
    const defaults = new Map(defaultTypes().map(t => [t.id, canonical(t)]));
    const remoteTypes = new Map(remote.entries.filter(e => e.collection === "types").map(e => [e.id, typeSchema.safeParse(e.versions[0].value)]));
    const remoteChildren = new Set(remote.entries.filter(e => e.collection === "children").map(e => e.id));
    const tracked = {
      ...mapped,
      types: mapped.types.filter(t => {
        const cloudType = remoteTypes.get(t.id);
        return !(cloudType?.success && defaults.get(t.id) === canonical(t) && fitsType(cloudType.data, mapped.records.filter(r => r.type === t.id)));
      }),
      // A merged child that shares the cloud id keeps the cloud profile, so it is not written locally.
      children: mapped.children.filter(c => !(merged.get(c.id) === c.id && remoteChildren.has(c.id))),
    };
    state = mergeStates(remote, trackChanges(null, tracked as Workspace, actor));
  }
  const base = { ...mapped, children: mapped.children.filter(c => !merged.has(c.id) || history) };
  return { state, workspace: visible(base, state, actor) };
}
