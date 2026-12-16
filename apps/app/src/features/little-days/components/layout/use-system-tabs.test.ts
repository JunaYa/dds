import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSystemTabs } from "./use-system-tabs";

const native = vi.hoisted(() => ({ invoke: vi.fn(), channel: null as null | { onmessage: (message: { page?: string; action?: string }) => void } }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: native.invoke,
  isTauri: () => false,
  Channel: class {
    onmessage = (_message: { page?: string; action?: string }) => {};
    constructor() { native.channel = this; }
  },
}));
beforeEach(() => {
  window.__DDS_NATIVE_NAVIGATION__ = true;
  native.invoke.mockReset().mockResolvedValue({ supported: true });
});
afterEach(() => { delete window.__DDS_NATIVE_NAVIGATION__; });

it("synchronizes native selection, labels, modal visibility and cleanup", async () => {
  const navigate = vi.fn();
  const { result, rerender, unmount } = renderHook(({ blocked, titles, theme }) =>
    useSystemTabs("Records", titles, blocked, navigate, theme), {
    initialProps: { blocked: false, titles: ["Records", "Analysis", "Profile"], theme: "light" as "light" | "dark" },
  });
  await waitFor(() => expect(result.current).toBe(true));
  act(() => native.channel!.onmessage({ page: "Analysis" }));
  expect(navigate).toHaveBeenCalledWith("Analysis");
  act(() => native.channel!.onmessage({ page: "invalid" }));
  expect(navigate).toHaveBeenCalledTimes(1);
  rerender({ blocked: true, titles: ["记录", "分析", "我的"], theme: "dark" });
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith(
    "plugin:native-navigation|updateTabs", expect.objectContaining({ visible: false, titles: ["记录", "分析", "我的"], theme: "dark" })));
  act(() => native.channel!.onmessage({ page: "My" }));
  expect(navigate).toHaveBeenCalledTimes(1);
  unmount();
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith("plugin:native-navigation|detach", expect.anything()));
});

it("retains web navigation on unsupported systems", async () => {
  native.invoke.mockResolvedValue({ supported: false });
  const { result } = renderHook(() => useSystemTabs("Records", ["Records", "Analysis", "Profile"], false, vi.fn()));
  await act(async () => {});
  expect(result.current).toBe(false);
  expect(native.invoke).not.toHaveBeenCalledWith("plugin:native-navigation|updateTabs", expect.anything());
});

it("detaches when unmounted during attachment", async () => {
  let finish!: (value: { supported: boolean }) => void;
  native.invoke.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const { unmount } = renderHook(() => useSystemTabs("Records", ["Records", "Analysis", "Profile"], false, vi.fn()));
  unmount();
  await act(async () => { finish({ supported: true }); });
  expect(native.invoke).toHaveBeenCalledWith("plugin:native-navigation|detach", expect.anything());
});

it("restores web navigation and detaches if native synchronization fails", async () => {
  const warning = vi.spyOn(console, "warn").mockImplementation(() => {});
  native.invoke.mockImplementation((name: string) => name.endsWith("updateTabs")
    ? Promise.reject(new Error("Bridge unavailable")) : Promise.resolve({ supported: true }));
  const { result } = renderHook(() => useSystemTabs("Records", ["Records", "Analysis", "Profile"], false, vi.fn()));
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith("plugin:native-navigation|detach", expect.anything()));
  expect(result.current).toBe(false);
  warning.mockRestore();
});


it("routes the native add action without switching tabs and ignores it while blocked", async () => {
  const navigate = vi.fn();
  const add = vi.fn();
  const { rerender, unmount } = renderHook(({ blocked }) =>
    useSystemTabs("My", ["Records", "Analysis", "Profile"], blocked, navigate, "dark", {
      title: "记一笔", onAdd: add,
    }), { initialProps: { blocked: false } });
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith(
    "plugin:native-navigation|updateTabs", expect.objectContaining({ addTitle: "记一笔" })));
  act(() => native.channel!.onmessage({ action: "add-record" }));
  expect(add).toHaveBeenCalledTimes(1);
  expect(navigate).not.toHaveBeenCalled();
  rerender({ blocked: true });
  act(() => native.channel!.onmessage({ action: "add-record" }));
  expect(add).toHaveBeenCalledTimes(1);
  unmount();
  act(() => native.channel!.onmessage({ action: "add-record" }));
  expect(add).toHaveBeenCalledTimes(1);
});

it("sends the mini player to the native accessory and routes its actions", async () => {
  const onOpen = vi.fn();
  const onToggle = vi.fn();
  const player = (playing: boolean, canPlay = true) => ({ title: "Lullaby", playing, canPlay,
    openLabel: "Open player", playLabel: "Play", pauseLabel: "Pause", onOpen, onToggle });
  const { result, rerender } = renderHook(({ playing, canPlay, blocked, covered = false }) =>
    useSystemTabs("Records", ["Records", "Analysis"], blocked, vi.fn(), "light", undefined,
      covered ? undefined : player(playing, canPlay)), {
    initialProps: { playing: false, canPlay: true, blocked: false } as
      { playing: boolean; canPlay: boolean; blocked: boolean; covered?: boolean },
  });
  await waitFor(() => expect(result.current).toBe(true));
  expect(native.invoke).toHaveBeenCalledWith("plugin:native-navigation|attachTabs", expect.objectContaining({
    player: { title: "Lullaby", playing: false, canPlay: true, openLabel: "Open player", playLabel: "Play", pauseLabel: "Pause" },
  }));
  rerender({ playing: true, canPlay: true, blocked: false });
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith("plugin:native-navigation|updateTabs",
    expect.objectContaining({ player: expect.objectContaining({ playing: true }) })));
  act(() => native.channel!.onmessage({ action: "open-player" }));
  act(() => native.channel!.onmessage({ action: "toggle-player" }));
  expect(onOpen).toHaveBeenCalledTimes(1);
  expect(onToggle).toHaveBeenCalledTimes(1);
  rerender({ playing: false, canPlay: false, blocked: false });
  act(() => native.channel!.onmessage({ action: "toggle-player" }));
  // Secondary pages hide the tabs but keep the player usable.
  rerender({ playing: false, canPlay: true, blocked: true });
  act(() => native.channel!.onmessage({ action: "open-player" }));
  expect(onOpen).toHaveBeenCalledTimes(2);
  rerender({ playing: false, canPlay: true, blocked: true, covered: true });
  await waitFor(() => expect(native.invoke).toHaveBeenLastCalledWith("plugin:native-navigation|updateTabs",
    expect.objectContaining({ player: undefined })));
  act(() => native.channel!.onmessage({ action: "open-player" }));
  expect(onToggle).toHaveBeenCalledTimes(1);
  expect(onOpen).toHaveBeenCalledTimes(2);
});
