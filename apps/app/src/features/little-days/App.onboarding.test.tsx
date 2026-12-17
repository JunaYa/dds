import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import App from "./App";
import { emptyWorkspace } from "./domain/model";
import { STORAGE_KEY } from "./storage/workspace";

const flags = vi.hoisted(() => ({ cloud: true }));
vi.mock("./sync/providers", async original => ({
  ...(await original<typeof import("./sync/providers")>()),
  cloudSyncAvailable: () => flags.cloud,
}));
// Simulates a successful first-time join that brings a child profile from the cloud.
vi.mock("./sync/CloudSettings", () => ({
  CloudSettings: ({ onJoined }: { onJoined?: () => void }) => <button type="button" onClick={() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...emptyWorkspace(), children: [{ id: "c", name: "Cloud baby", birthday: "2026-01-01" }], child: "c" }));
    onJoined?.();
    window.dispatchEvent(new StorageEvent("storage", { key: STORAGE_KEY }));
  }}>Simulate join</button>,
}));

beforeEach(() => {
  flags.cloud = true;
  localStorage.clear();
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn().mockImplementation(() => ({ matches: false, addEventListener() {}, removeEventListener() {} })),
  });
});

it("onboarding offers cloud and backup restore", () => {
  render(<App />);
  expect(screen.getByText("Already have data?")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Sync from cloud" }));
  expect(screen.getByRole("heading", { name: "Cloud sync" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "← Back" }));
  fireEvent.click(screen.getByRole("button", { name: "Restore from a backup file" }));
  expect(screen.getByRole("heading", { name: "Import and export" })).toBeInTheDocument();
});

it("onboarding hides cloud restore when unavailable", () => {
  flags.cloud = false;
  render(<App />);
  expect(screen.queryByRole("button", { name: "Sync from cloud" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Restore from a backup file" })).toBeInTheDocument();
});

it("returns to records after a cloud restore", () => {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Sync from cloud" }));
  fireEvent.click(screen.getByRole("button", { name: "Simulate join" }));
  expect(screen.queryByRole("heading", { name: "Cloud sync" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Simulate join" })).not.toBeInTheDocument();
});
