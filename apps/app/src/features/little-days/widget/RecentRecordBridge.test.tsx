import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { OverlayProvider } from "@vita/ui/overlay";
import { WorkspaceModal } from "../components/dialogs/WorkspaceModal";
import { emptyWorkspace } from "../domain/model";
import { LocaleProvider } from "../i18n/LocaleProvider";
import { WorkspaceProvider } from "../state/WorkspaceProvider";
import { loadWorkspace, saveSyncedWorkspace, STORAGE_KEY } from "../storage/workspace";
import { RecentRecordBridge } from "./RecentRecordBridge";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
afterEach(() => vi.restoreAllMocks());

beforeEach(() => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("iPhone");
  localStorage.clear();
  invoke.mockReset();
  const data = emptyWorkspace();
  data.children = ["a", "b"].map(id => ({ id, name: id, birthday: "2026-01-01" }));
  data.child = "a";
  localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
});
function mount(child: string, type: string) {
  let pending: { id: string; child: string; type: string } | null = { id: "widget-test", child, type };
  invoke.mockImplementation(async (command: string) => {
    if (command === "plugin:native-navigation|nextWidgetRequest") return pending;
    if (command === "plugin:native-navigation|dismissWidgetRequest") pending = null;
  });
  render(<OverlayProvider><LocaleProvider><WorkspaceProvider>
    <RecentRecordBridge /><WorkspaceModal />
  </WorkspaceProvider></LocaleProvider></OverlayProvider>);
}
it.each(["iPhone", "Android"])("opens the widget's form on %s and publishes its timestamp after saving", async platform => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(platform);
  mount("b", "diaper");
  expect(await screen.findByText("Recording for b.")).toBeInTheDocument();
  expect(loadWorkspace().data.records).toHaveLength(0);
  fireEvent.click(screen.getByRole("radio", { name: "Wet", exact: true }));
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|updateWidgetSnapshot",
    expect.objectContaining({ latest: { b: { diaper: expect.any(Number) } } })));
  expect(loadWorkspace().data.records[0]).toMatchObject({ child: "b", type: "diaper" });
});
it("discards a stale widget selection without changing the active baby", async () => {
  mount("deleted", "feed");
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|dismissWidgetRequest", { id: "widget-test" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(loadWorkspace().data.child).toBe("a");
});

it("uses the latest timestamp per baby and type after a synced deletion", async () => {
  const { data } = loadWorkspace();
  const entries = ["12:00", "08:00"].map(time => ({
    child: "a", id: time, type: "feed", time: `2026-11-12T${time}`, values: {}, note: "",
  }));
  data.records = entries;
  localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  mount("deleted", "feed");
  const expectTime = (time: string) => expect(invoke).toHaveBeenCalledWith(
    "plugin:native-navigation|updateWidgetSnapshot",
    expect.objectContaining({ latest: { a: { feed: new Date(time).getTime() / 1000 } } }),
  );
  await waitFor(() => expectTime(entries[0].time));
  act(() => { saveSyncedWorkspace({ ...data, records: entries.slice(1) }, loadWorkspace().raw); });
  await waitFor(() => expectTime(entries[1].time));
});

it.each(["iPhone", "Android"])("publishes custom record types and opens their selected form on %s", async platform => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(platform);
  const { data } = loadWorkspace();
  data.types.push({ id: "custom-reading", name: "Custom reading", icon: "spark", description: "",
    fields: [{ id: "reading", kind: "measure", label: "Reading", unit: "", options: "" }] });
  localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  mount("b", "custom-reading");
  expect(await screen.findByText("Recording for b.")).toBeInTheDocument();
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|updateWidgetSnapshot",
    expect.objectContaining({ types: expect.arrayContaining([
      expect.objectContaining({ id: "feed" }), expect.objectContaining({ id: "sleep" }),
      { id: "custom-reading", name: "Custom reading" },
    ]) })));
  fireEvent.change(screen.getByLabelText("Reading"), { target: { value: "12" } });
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(loadWorkspace().data.records[0]).toMatchObject({ child: "b", type: "custom-reading", values: { reading: 12 } });
});

it.each([
  ["iPhone", "feed"], ["iPhone", "sleep"], ["Android", "feed"], ["Android", "sleep"],
])("opens the independent %s %s widget for its configured baby", async (platform, type) => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(platform);
  mount("b", type);
  expect(await screen.findByText("Recording for b.")).toBeInTheDocument();
  expect(screen.getByLabelText("Record type")).toHaveValue(type);
  expect(loadWorkspace().data.records).toHaveLength(0);
});

it("applies queued feeding actions from widgets and publishes the nursing timer", async () => {
  const queue = [
    { id: "10000000-0000-4000-8000-000000000001", kind: "startNursing", child: "b", at: Date.now() - 60_000 },
    { id: "not-valid", kind: "explode" },
    { id: "10000000-0000-4000-8000-000000000002", kind: "switchSide", side: "right", at: Date.now() - 30_000 },
  ];
  invoke.mockImplementation(async (command: string, args?: { id: string }) => {
    if (command === "plugin:native-navigation|nextFeedingAction") return queue[0] ?? null;
    if (command === "plugin:native-navigation|dismissFeedingAction") queue.splice(queue.findIndex(item => item.id === args!.id), 1);
    return null;
  });
  render(<OverlayProvider><LocaleProvider><WorkspaceProvider><RecentRecordBridge /></WorkspaceProvider></LocaleProvider></OverlayProvider>);
  await waitFor(() => expect(queue).toHaveLength(0));
  expect(loadWorkspace().data.session).toMatchObject({ child: "b", nursing: { side: "right" } });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|updateWidgetSnapshot",
    expect.objectContaining({ feeding: expect.objectContaining({ session: expect.objectContaining({ child: "b", side: "right" }) }) })));
});

it("does not publish feeding data or read feeding actions on Android", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android");
  invoke.mockResolvedValue(null);
  render(<OverlayProvider><LocaleProvider><WorkspaceProvider><RecentRecordBridge /></WorkspaceProvider></LocaleProvider></OverlayProvider>);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|updateWidgetSnapshot", expect.anything()));
  expect(invoke).not.toHaveBeenCalledWith("plugin:native-navigation|nextFeedingAction");
  expect(invoke.mock.calls.find(([command]) => command === "plugin:native-navigation|updateWidgetSnapshot")![1]).not.toHaveProperty("feeding");
});
