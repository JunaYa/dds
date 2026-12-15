import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";
import { validateState, canonical } from "./engine";
import type { SyncState } from "./schema";
import type { Provider } from "./providers";
export type { Provider } from "./providers";
export const statusSchema = z.object({ configured: z.boolean(), connected: z.boolean(), account: z.string().optional(), expiresAt: z.number().optional() });
export async function cloudStatus(provider: Provider) { return statusSchema.parse(await invoke("plugin:cloud-sync|status", { provider })); }
export async function pull(provider: Provider, account: string) {
  const response = z.object({ account: z.string(), snapshots: z.array(z.string().max(20 * 1024 * 1024)).max(1000) }).parse(await invoke("plugin:cloud-sync|pull", { provider, account }));
  if (response.account !== account) throw Error("Cloud account changed. Reconnect to continue");
  return response.snapshots.map(text => validateState(JSON.parse(text)));
}
export async function push(provider: Provider, account: string, state: SyncState) {
  await invoke("plugin:cloud-sync|push", { provider, account, content: canonical(state) });
}

const authorizationSchema = z.object({ url: z.url(), expiresAt: z.number().positive() });
export async function beginAuthorization(provider: Provider) {
  return authorizationSchema.parse(await invoke("plugin:cloud-sync|begin_auth", { provider }));
}
export async function pollAuthorization(provider: Provider) {
  return z.boolean().parse(await invoke("plugin:cloud-sync|poll_auth", { provider }));
}
export async function disconnectProvider(provider: Provider) {
  await invoke("plugin:cloud-sync|disconnect", { provider });
}

export const vaultStatusSchema = z.object({
  state: z.enum(["disconnected", "uninitialized", "locked", "unlocked", "unsupported"]),
  keyId: z.string().optional(),
});
export type VaultStatus = z.infer<typeof vaultStatusSchema>;
export const vaultSetupSchema = z.object({
  state: z.literal("unlocked"),
  keyId: z.string(),
  recoveryCode: z.string().optional(),
});
export const vaultUnlockSchema = z.object({
  state: z.literal("unlocked"),
  keyId: z.string(),
});
export const backupPushSchema = z.object({
  name: z.string().min(1),
  folder: z.string().min(1),
});

export async function vaultStatus(provider: Provider) {
  return vaultStatusSchema.parse(await invoke("plugin:cloud-sync|vault_status", { provider }));
}
export async function setupVault(provider: Provider, passphrase?: string) {
  return vaultSetupSchema.parse(
    await invoke("plugin:cloud-sync|vault_setup", {
      provider,
      passphrase: passphrase?.trim() ? passphrase : null,
    }),
  );
}
export async function unlockVault(provider: Provider, passphrase: string) {
  return vaultUnlockSchema.parse(
    await invoke("plugin:cloud-sync|vault_unlock", { provider, passphrase }),
  );
}
export async function pushCloudBackup(provider: Provider, account: string, content: string) {
  return backupPushSchema.parse(
    await invoke("plugin:cloud-sync|backup_push", { provider, account, content }),
  );
}
