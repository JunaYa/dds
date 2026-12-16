import { feedback } from "../../haptics/feedback";
import { useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";

export type SystemTab = "Records" | "Analysis";
const systemTabs: readonly string[] = ["Records", "Analysis"];
const command = "plugin:native-navigation|";
type RecordAction = { title: string; onAdd: () => void };
/** Native now-playing accessory; labels are localized by the caller. */
export type SystemPlayer = {
  title: string; playing: boolean; canPlay: boolean;
  openLabel: string; playLabel: string; pauseLabel: string;
  onOpen: () => void; onToggle: () => void;
};

export function useSystemTabs(page: SystemTab, titles: string[], blocked: boolean,
  onNavigate: (page: SystemTab) => void, theme: "light" | "dark" = "light", recordAction?: RecordAction,
  player?: SystemPlayer) {
  const [active, setActive] = useState(false);
  const latest = useRef({ page, titles, blocked, onNavigate, theme, recordAction, player });
  latest.current = { page, titles, blocked, onNavigate, theme, recordAction, player };
  const sync = useRef<(() => void) | null>(null);
  const titleKey = JSON.stringify(titles);

  useEffect(() => {
    if (!window.__DDS_NATIVE_NAVIGATION__) return;
    const session = crypto.randomUUID();
    let disposed = false;
    let attached = false;
    let queue = Promise.resolve();
    const detach = () => invoke(`${command}detach`, { session }).catch((error: unknown) => {
      console.warn("Unable to detach system tabs", error);
    });
    const options = () => ({ session, page: latest.current.page,
      titles: latest.current.titles, theme: latest.current.theme, visible: !latest.current.blocked,
      addTitle: latest.current.recordAction?.title, player: nativePlayer(latest.current.player) });
    const update = () => {
      if (!attached || disposed) return;
      queue = queue.then(async () => {
        if (!disposed) await invoke(`${command}updateTabs`, options());
      }).catch(async (error: unknown) => {
        console.warn("System tabs unavailable; restoring web navigation", error);
        disposed = true;
        setActive(false);
        await detach();
      });
    };
    sync.current = update;
    const onSelect = new Channel<{ page?: string; action?: string }>();
    onSelect.onmessage = ({ page: target, action }) => {
      if (!disposed && !latest.current.blocked && action === "add-record") {
        if (latest.current.recordAction) feedback();
        latest.current.recordAction?.onAdd();
        return;
      }
      const player = latest.current.player;
      // The player stays on secondary pages; callers omit it while a dialog covers the page.
      if (!disposed && player && action === "open-player") {
        player.onOpen();
        return;
      }
      if (!disposed && player?.canPlay && action === "toggle-player") {
        feedback();
        player.onToggle();
        return;
      }
      if (!disposed && !latest.current.blocked &&
        target && systemTabs.includes(target)) {
        if (target !== latest.current.page) feedback();
        latest.current.onNavigate(target as SystemTab);
      }
    };
    queue = invoke<{ supported: boolean }>(`${command}attachTabs`, {
      ...options(), onSelect,
    }).then(({ supported }) => {
      if (disposed || !supported) return;
      attached = true;
      setActive(true);
      update();
    }).catch((error: unknown) => {
      console.warn("System tabs unavailable; keeping web navigation", error);
    });
    return () => {
      disposed = true;
      sync.current = null;
      onSelect.onmessage = () => {};
      void queue.finally(detach).catch((error: unknown) => {
        console.warn("Unable to detach system tabs", error);
      });
    };
  }, []);
  const playerKey = JSON.stringify(nativePlayer(player));
  useEffect(() => { sync.current?.(); }, [page, blocked, titleKey, theme, recordAction?.title, playerKey]);
  return active;
}

function nativePlayer(player?: SystemPlayer) {
  if (!player) return undefined;
  const { title, playing, canPlay, openLabel, playLabel, pauseLabel } = player;
  return { title, playing, canPlay, openLabel, playLabel, pauseLabel };
}
