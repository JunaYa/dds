import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SyncProvider } from "./SyncProvider";
import { useCloudSync } from "./SyncContext";
import { emptyWorkspace, type Workspace } from "../domain/model";
import { conflicts, trackChanges } from "./engine";
import { loadRecovery } from "../storage/workspace";
import type { JoinPreview } from "./SyncContext";
const cloud = vi.hoisted(() => ({ pull: vi.fn(), push: vi.fn(), status: vi.fn(), app: {} as Record<string, unknown> }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
const platform = vi.hoisted(() => ({ ios: false }));
vi.mock("../components/layout/ios-platform", () => ({ isIosApp: () => platform.ios }));
vi.mock("./transport", () => ({ pull: cloud.pull, push: cloud.push, cloudStatus: cloud.status }));
vi.mock("../hooks/useApp", () => ({ useApp: () => cloud.app }));
const actor = "10000000-0000-4000-8000-000000000001";
let data: Workspace, raw: string;
beforeEach(() => {
  platform.ios = false;
  vi.clearAllMocks(); localStorage.clear();
  localStorage.setItem("little-days.cloud-binding", JSON.stringify({provider:"icloud",account:"test"}));
  data = { ...emptyWorkspace(), children: [{id:"baby",name:"Baby",birthday:"2026-01-01"}],child:"baby",syncOwner:"icloud:test" };
  data.sync = trackChanges(null,data,actor); raw = JSON.stringify(data);
  cloud.app = { modal:null,nursingOpen:false,session:null,
    syncSnapshot: () => ({data,raw}),
    acceptSync: vi.fn((next: Workspace, expected: string) => { expect(expected).toBe(raw); data=next;raw=JSON.stringify(next); }),
  };
  cloud.pull.mockResolvedValue([]); cloud.push.mockResolvedValue(undefined);
});
afterEach(() => { cleanup(); vi.unstubAllEnvs(); });
const render = () => renderHook(useCloudSync, { wrapper: SyncProvider });
it("does not resume or enable a stored cloud binding in the iOS release", async () => {
  platform.ios = true;
  vi.stubEnv("DEV", false);
  const view = render();
  await act(async () => { expect(await view.result.current.preview("icloud")).toBeNull(); });
  expect(view.result.current.binding).toBeNull();
  expect(cloud.status).not.toHaveBeenCalled();
  expect(cloud.pull).not.toHaveBeenCalled();
  expect(cloud.push).not.toHaveBeenCalled();
  expect(localStorage.getItem("little-days.cloud-binding")).not.toBeNull();
});
it("uploads only after reading cloud data and skips unchanged revisions", async () => {
  cloud.pull.mockResolvedValue([data.sync]);
  const view = render();
  await waitFor(() => expect(view.result.current.lastSync).not.toBe(""));
  expect(cloud.push).not.toHaveBeenCalled();
});
it("merges edits saved while the network request is in flight", async () => {
  let finish!: (value: unknown[]) => void;
  cloud.pull.mockImplementation(() => new Promise(resolve => { finish=resolve; }));
  const view = render();
  await waitFor(() => expect(cloud.pull).toHaveBeenCalled());
  const next = structuredClone(data); next.children[0].name="New name";
  next.sync=trackChanges(data,next,actor);data=next;raw=JSON.stringify(next);
  await act(async () => finish([]));
  await waitFor(() => expect(view.result.current.busy).toBe(false));
  expect(cloud.push.mock.calls[0][2].entries.find((e: {collection:string})=>e.collection==="children").versions[0].value.name).toBe("New name");
});
it("pausing during download prevents applying and uploading that result", async () => {
  let finish!: (value: unknown[]) => void;
  cloud.pull.mockImplementation(() => new Promise(resolve => { finish=resolve; }));
  const view=render();
  await waitFor(() => expect(cloud.pull).toHaveBeenCalled());
  act(() => view.result.current.disable());
  await act(async () => finish([]));
  expect(cloud.push).not.toHaveBeenCalled(); expect(cloud.app.acceptSync).not.toHaveBeenCalled();
});
it("keeps local records intact when a cloud request fails", async () => {
  const original=raw;cloud.pull.mockRejectedValue(Error("offline"));
  const view=render();
  await waitFor(()=>expect(view.result.current.error).toBe("offline"));
  expect(raw).toBe(original);expect(cloud.push).not.toHaveBeenCalled();
});
it("defers synchronization during a record edit", () => {
  cloud.app.modal={kind:"record"};render();expect(cloud.pull).not.toHaveBeenCalled();
});
it("does not send local data when the cloud binding belongs to another account", async () => {
  data.syncOwner="icloud:other";
  const view=render();
  await waitFor(()=>expect(view.result.current.error).toMatch(/Reconnect/));
  expect(cloud.push).not.toHaveBeenCalled();
});

const cloudActor = "10000000-0000-4000-8000-000000000009";
function cloudState(rename = false) {
  const cloudData: Workspace = { ...emptyWorkspace(), children: [{ id: "c", name: "Cloud", birthday: "2026-01-01" }], child: "c" };
  if (rename) cloudData.types = cloudData.types.map((t, i) => i === 0 ? { ...t, name: "Custom" } : t);
  return trackChanges(null, cloudData, cloudActor);
}
function unbound(next: Workspace = { ...emptyWorkspace(), children: [{ id: "baby", name: "Baby", birthday: "2026-01-01" }], child: "baby" }) {
  localStorage.removeItem("little-days.cloud-binding");
  data = next; raw = JSON.stringify(data);
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "test" });
}
async function previewed(remote = cloudState()) {
  cloud.pull.mockResolvedValue([remote]);
  const view = render();
  let preview: JoinPreview | null = null;
  await act(async () => { preview = await view.result.current.preview("icloud"); });
  return { view, preview: preview! as JoinPreview };
}
it("preview reads the cloud without uploading or binding", async () => {
  unbound();
  const { view, preview } = await previewed();
  expect(preview.cloudChildren[0].id).toBe("c");
  expect(cloud.push).not.toHaveBeenCalled();
  expect(view.result.current.binding).toBeNull();
  expect(localStorage.getItem("little-days.cloud-binding")).toBeNull();
  expect(cloud.app.acceptSync).not.toHaveBeenCalled();
});
it("join merges the chosen child and then uploads", async () => {
  unbound({ ...emptyWorkspace(), children: [{ id: "baby", name: "Baby", birthday: "2026-01-01" }], child: "baby", records: [{ id: "r1", child: "baby", type: "feed", time: "2026-10-01T12:00", values: {}, note: "" }] });
  const { view, preview } = await previewed();
  let ok = false;
  await act(async () => { ok = await view.result.current.join(preview, { mode: "merge", targets: { baby: "c" } }); });
  expect(ok).toBe(true);
  expect(data.children.map(c => c.id)).toEqual(["c"]);
  expect(data.syncOwner).toBe("icloud:test");
  expect(view.result.current.binding).toEqual({ provider: "icloud", account: "test" });
  await waitFor(() => expect(cloud.push).toHaveBeenCalled());
  expect(cloud.push.mock.calls[0][2].entries.some((e: { collection: string; id: string }) => e.collection === "children" && e.id === "baby")).toBe(false);
  expect(cloud.push.mock.calls[0][2].entries.find((e: { id: string }) => e.id === "r1").versions[0].value.child).toBe("c");
});
it("joins a fresh device by adopting cloud data", async () => {
  unbound(emptyWorkspace());
  const { view, preview } = await previewed(cloudState(true));
  await act(async () => { await view.result.current.join(preview, { mode: "replace" }); });
  expect(data.children.map(c => c.id)).toEqual(["c"]);
  expect(conflicts(data.sync!)).toHaveLength(0);
  expect(Object.keys(data.sync!.clock)).toEqual([cloudActor]);
});
it("replace saves a recovery copy first", async () => {
  unbound();
  const { view, preview } = await previewed();
  await act(async () => { await view.result.current.join(preview, { mode: "replace" }); });
  expect(loadRecovery()!.workspace.children[0].id).toBe("baby");
  expect(data.children.map(c => c.id)).toEqual(["c"]);
});
it("rejects a stale preview", async () => {
  unbound();
  const { view, preview } = await previewed();
  data = { ...data, children: [{ ...data.children[0], name: "Edited" }] }; raw = JSON.stringify(data);
  let ok = true;
  await act(async () => { ok = await view.result.current.join(preview, { mode: "replace" }); });
  expect(ok).toBe(false);
  expect(view.result.current.error).toMatch(/Review again/);
  expect(view.result.current.binding).toBeNull();
  expect(cloud.push).not.toHaveBeenCalled();
});
it("refuses to join while a timer runs", async () => {
  unbound();
  const { view, preview } = await previewed();
  cloud.app.session = { child: "baby", type: "feed", time: "2026-10-01T12:00", started: 0, elapsed: 0 };
  let ok = true;
  await act(async () => { ok = await view.result.current.join(preview, { mode: "replace" }); });
  expect(ok).toBe(false);
  expect(localStorage.getItem("little-days.cloud-binding")).toBeNull();
});
it("rejoining the same account keeps this device's id and history", async () => {
  localStorage.removeItem("little-days.cloud-binding");
  localStorage.setItem("little-days.sync-device", actor);
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "test" });
  const { view, preview } = await previewed(data.sync!);
  await act(async () => { await view.result.current.join(preview, { mode: "merge", targets: { baby: "baby" } }); });
  expect(localStorage.getItem("little-days.sync-device")).toBe(actor);
  expect(Object.keys(data.sync!.clock)).toEqual([actor]);
});
it("writes nothing extra when saving the joined data fails", async () => {
  unbound();
  localStorage.setItem("little-days.sync-device", actor);
  const { view, preview } = await previewed();
  cloud.app.acceptSync = vi.fn(() => { throw Error("Storage full"); });
  let ok = true;
  await act(async () => { ok = await view.result.current.join(preview, { mode: "replace" }); });
  expect(ok).toBe(false);
  expect(loadRecovery()).toBeNull();
  expect(localStorage.getItem("little-days.sync-device")).toBe(actor);
  expect(localStorage.getItem("little-days.cloud-binding")).toBeNull();
});
