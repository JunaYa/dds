import { beforeEach, expect, it, vi } from "vitest";
import {
  beginAuthorization,
  pollAuthorization,
  disconnectProvider,
  pull,
  vaultStatus,
  setupVault,
  unlockVault,
  pushCloudBackup,
} from "./transport";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => invoke.mockReset());

it("routes every authorization operation to the chosen provider", async () => {
  invoke.mockResolvedValueOnce({ url: "https://openapi.alipan.com/oauth/qrcode/test", expiresAt: 123 });
  await beginAuthorization("alipan");
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|begin_auth", { provider: "alipan" });
  invoke.mockResolvedValueOnce(false);
  expect(await pollAuthorization("alipan")).toBe(false);
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|poll_auth", { provider: "alipan" });
  await disconnectProvider("alipan");
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|disconnect", { provider: "alipan" });
});
it("rejects invalid authorization responses and account changes", async () => {
  invoke.mockResolvedValueOnce({ url: "invalid", expiresAt: 123 });
  await expect(beginAuthorization("alipan")).rejects.toThrow();
  invoke.mockResolvedValueOnce("true");
  await expect(pollAuthorization("alipan")).rejects.toThrow();
  invoke.mockResolvedValueOnce({ account: "other", snapshots: [] });
  await expect(pull("icloud", "expected")).rejects.toThrow("Cloud account changed");
});
it("routes vault and encrypted cloud backup operations with schema validation", async () => {
  invoke.mockResolvedValueOnce({ state: "uninitialized" });
  expect(await vaultStatus("alipan")).toEqual({ state: "uninitialized" });
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|vault_status", { provider: "alipan" });

  invoke.mockResolvedValueOnce({ state: "unlocked", keyId: "k1" });
  expect(await setupVault("alipan", "correct horse battery")).toEqual({ state: "unlocked", keyId: "k1" });
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|vault_setup", {
    provider: "alipan",
    passphrase: "correct horse battery",
  });

  invoke.mockResolvedValueOnce({ state: "unlocked", keyId: "k2", recoveryCode: "ABCD-EFGH-IJKL" });
  expect(await setupVault("alipan_web", "   ")).toEqual({
    state: "unlocked",
    keyId: "k2",
    recoveryCode: "ABCD-EFGH-IJKL",
  });
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|vault_setup", {
    provider: "alipan_web",
    passphrase: null,
  });

  invoke.mockResolvedValueOnce({ state: "unlocked", keyId: "k1" });
  expect(await unlockVault("alipan", "correct horse battery")).toEqual({ state: "unlocked", keyId: "k1" });
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|vault_unlock", {
    provider: "alipan",
    passphrase: "correct horse battery",
  });

  invoke.mockResolvedValueOnce({ name: "backup-2026.enc", folder: "Little-days/Backups" });
  expect(await pushCloudBackup("alipan", "acc-1", "{\"version\":1}")).toEqual({
    name: "backup-2026.enc",
    folder: "Little-days/Backups",
  });
  expect(invoke).toHaveBeenLastCalledWith("plugin:cloud-sync|backup_push", {
    provider: "alipan",
    account: "acc-1",
    content: "{\"version\":1}",
  });

  invoke.mockResolvedValueOnce({ state: "unknown" });
  await expect(vaultStatus("alipan")).rejects.toThrow();
  invoke.mockResolvedValueOnce({ name: "", folder: "Little-days/Backups" });
  await expect(pushCloudBackup("alipan", "acc-1", "{}")).rejects.toThrow();
});
