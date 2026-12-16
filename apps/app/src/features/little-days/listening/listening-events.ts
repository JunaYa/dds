import type { Track } from "~/audio/model";

export function openListening(category: Track["category"]) {
  window.dispatchEvent(new CustomEvent("little-days-listening", { detail: category }));
}
export function openPlayer() {
  window.dispatchEvent(new Event("little-days-player"));
}

/** What the shared mini player shows; published by the listening hub. */
export type MiniPlayer = { title: string | null; playing: boolean; canPlay: boolean; toggle: () => void };
let miniPlayer: MiniPlayer = { title: null, playing: false, canPlay: false, toggle: () => {} };
const listeners = new Set<() => void>();
export function publishMiniPlayer(next: MiniPlayer) {
  miniPlayer = next;
  listeners.forEach(listener => listener());
}
export function subscribeMiniPlayer(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export const getMiniPlayer = () => miniPlayer;
