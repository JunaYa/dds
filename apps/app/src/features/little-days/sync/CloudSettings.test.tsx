import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CloudSettings } from "./CloudSettings";
import { emptyWorkspace } from "../domain/model";
const cloud = vi.hoisted(() => ({
  status: vi.fn(),
  enable: vi.fn(),
  native: true,
  ios: false,
  begin: vi.fn(),
  poll: vi.fn(),
  disconnect: vi.fn(),
  vaultStatus: vi.fn(),
  setupVault: vi.fn(),
  unlockVault: vi.fn(),
  pushCloudBackup: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => cloud.native, invoke: vi.fn() }));
vi.mock("../components/layout/ios-platform", () => ({ isIosApp: () => cloud.ios }));
vi.mock("../hooks/useApp", () => ({ useApp: () => ({ data: emptyWorkspace(), session: null }) }));
vi.mock("../i18n/useI18n", () => ({ useI18n: () => ({ tr: (text: string) => text }) }));
vi.mock("./transport", () => ({
  cloudStatus: cloud.status,
  beginAuthorization: cloud.begin,
  pollAuthorization: cloud.poll,
  disconnectProvider: cloud.disconnect,
  vaultStatus: cloud.vaultStatus,
  setupVault: cloud.setupVault,
  unlockVault: cloud.unlockVault,
  pushCloudBackup: cloud.pushCloudBackup,
}));
vi.mock("./SyncContext", () => ({ useCloudSync: () => ({ binding:null,busy:false,error:"",lastSync:"",enable:cloud.enable }) }));
beforeEach(() => {
  vi.clearAllMocks();
  cloud.native=true;
  cloud.ios=false;
  cloud.vaultStatus.mockResolvedValue({ state: "unsupported" });
});
afterEach(cleanup);
it("does not offer authorization for an unconfigured application", async () => {
  cloud.status.mockResolvedValue({configured:false,connected:false});render(<CloudSettings />);
  await screen.findByText(/not configured in this build/);
  expect(screen.queryByRole("button",{name:"Connect Alipan"})).not.toBeInTheDocument();
  expect(screen.getByRole("button",{name:"Enable automatic sync"})).toBeDisabled();
  expect(cloud.enable).not.toHaveBeenCalled();
});
it("requires explicit upload consent even for an already authorized account", async () => {
  cloud.status.mockResolvedValue({configured:true,connected:true,account:"test"});render(<CloudSettings />);
  await screen.findByRole("button",{name:"Reconnect Alipan"});
  const enable=screen.getByRole("button",{name:"Enable automatic sync"});expect(enable).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox",{name:/Upload this device/}));
  await waitFor(()=>expect(enable).toBeEnabled());fireEvent.click(enable);
  expect(cloud.enable).toHaveBeenCalledWith("alipan");
});
it("does not call native transports in the browser", () => {
  cloud.native=false;render(<CloudSettings />);
  expect(screen.getByText(/installed app/)).toBeInTheDocument();expect(cloud.status).not.toHaveBeenCalled();
});

it("offers both providers on iOS and switches authorization by capability", async () => {
  cloud.ios=true;
  cloud.status.mockResolvedValue({configured:true,connected:false});
  render(<CloudSettings />);
  await screen.findByRole("button", {name:"Check iCloud again"});
  expect(screen.queryByRole("button", {name:"Connect Alipan"})).not.toBeInTheDocument();
  fireEvent.change(screen.getByRole("combobox"), {target:{value:"alipan"}});
  cloud.begin.mockResolvedValue({url:"https://openapi.alipan.com/oauth/qrcode/test", expiresAt:Date.now()/1000+180});
  fireEvent.click(await screen.findByRole("button", {name:"Connect Alipan"}));
  await screen.findByAltText("Alipan authorization QR code");
  expect(cloud.begin).toHaveBeenCalledWith("alipan");
  expect(screen.getByRole("combobox")).toBeDisabled();
  fireEvent.click(screen.getByRole("button", {name:"Cancel"}));
  expect(screen.queryByAltText("Alipan authorization QR code")).not.toBeInTheDocument();
});

it("runs webview authorization without a QR code and finishes when native login completes", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: false });
  render(<CloudSettings />);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "alipan_web" } });
  cloud.begin.mockResolvedValue({ url: "https://www.alipan.com/sign/in", expiresAt: Date.now() / 1000 + 600 });
  cloud.poll.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  fireEvent.click(await screen.findByRole("button", { name: "Open Alipan web login" }));
  await screen.findByText(/Finish signing in to Alipan/);
  expect(screen.queryByRole("img")).not.toBeInTheDocument();
  expect(cloud.begin).toHaveBeenCalledWith("alipan_web");
  await screen.findByRole("button", { name: "Sign in to Alipan web again" }, { timeout: 4000 });
});

it("shows a cancelled web login as an error and allows retrying", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: false });
  render(<CloudSettings />);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "alipan_web" } });
  cloud.begin.mockResolvedValue({ url: "https://www.alipan.com/sign/in", expiresAt: Date.now() / 1000 + 600 });
  cloud.poll.mockRejectedValueOnce(new Error("Web login was cancelled"));
  fireEvent.click(await screen.findByRole("button", { name: "Open Alipan web login" }));
  await screen.findByText(/Finish signing in to Alipan/);
  const alert = await screen.findByRole("alert", {}, { timeout: 3000 });
  expect(alert).toHaveTextContent(/Web login was cancelled/);
  expect(await screen.findByRole("button", { name: "Open Alipan web login" })).toBeEnabled();
  expect(cloud.disconnect).not.toHaveBeenCalled();
});

it("shows the setup message when the build does not include web login", async () => {
  cloud.status.mockResolvedValue({ configured: false, connected: false });
  render(<CloudSettings />);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "alipan_web" } });
  await screen.findByText(/only available in personal builds/);
  expect(screen.queryByRole("button", { name: "Open Alipan web login" })).not.toBeInTheDocument();
});

it("blocks enabling sync while vault is uninitialized and displays generated recovery code after setup", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "acc-1" });
  cloud.vaultStatus.mockResolvedValue({ state: "uninitialized" });
  cloud.setupVault.mockResolvedValue({ state: "unlocked", keyId: "k1", recoveryCode: "REC-1234-ABCD" });
  render(<CloudSettings />);
  await screen.findByText(/End-to-end encryption protects your cloud data/);
  fireEvent.click(screen.getByRole("checkbox", { name: /Upload this device/ }));
  const enable = screen.getByRole("button", { name: "Enable automatic sync" });
  expect(enable).toBeDisabled();
  expect(screen.getByRole("button", { name: "Set encryption passphrase" })).toBeDisabled();

  fireEvent.click(screen.getByRole("button", { name: "Generate recovery code" }));
  await screen.findByText(/End-to-end sync encryption unlocked/);
  expect(cloud.setupVault).toHaveBeenCalledWith("alipan");
  expect(screen.getByText("REC-1234-ABCD")).toBeInTheDocument();
  await waitFor(() => expect(enable).toBeEnabled());
});

it("prompts for passphrase when vault is locked, unlocks via unlockVault, and re-enables sync", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "acc-1" });
  cloud.vaultStatus.mockResolvedValue({ state: "locked", keyId: "k1" });
  cloud.unlockVault.mockResolvedValue({ state: "unlocked", keyId: "k1" });
  render(<CloudSettings />);
  await screen.findByText(/Cloud data is encrypted/);
  fireEvent.click(screen.getByRole("checkbox", { name: /Upload this device/ }));
  const enable = screen.getByRole("button", { name: "Enable automatic sync" });
  expect(enable).toBeDisabled();

  const unlock = screen.getByRole("button", { name: "Unlock sync encryption" });
  expect(unlock).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Sync passphrase"), { target: { value: "my-secret-pass" } });
  expect(unlock).toBeEnabled();
  fireEvent.click(unlock);

  await screen.findByText(/End-to-end sync encryption unlocked/);
  expect(cloud.unlockVault).toHaveBeenCalledWith("alipan", "my-secret-pass");
  await waitFor(() => expect(enable).toBeEnabled());
});

it("uploads an encrypted backup to Little-days/Backups when vault is unlocked", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "acc-1" });
  cloud.vaultStatus.mockResolvedValue({ state: "unlocked", keyId: "k1" });
  cloud.pushCloudBackup.mockResolvedValue({ name: "little-days-2026.enc", folder: "Little-days/Backups" });
  render(<CloudSettings />);
  const upload = await screen.findByRole("button", { name: "Upload encrypted backup to cloud" });
  fireEvent.click(upload);

  await screen.findByText("Encrypted backup saved to Little-days/Backups: little-days-2026.enc");
  expect(cloud.pushCloudBackup).toHaveBeenCalledWith("alipan", "acc-1", expect.any(String));
});

it("copies the generated recovery code with one tap", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "acc-1" });
  cloud.vaultStatus.mockResolvedValue({ state: "uninitialized" });
  cloud.setupVault.mockResolvedValue({ state: "unlocked", keyId: "k1", recoveryCode: "REC-COPY-9999" });
  render(<CloudSettings />);

  fireEvent.click(await screen.findByRole("button", { name: "Generate recovery code" }));
  const copy = await screen.findByRole("button", { name: "Copy recovery code" });
  fireEvent.click(copy);

  await screen.findByRole("button", { name: "Copied" });
  expect(writeText).toHaveBeenCalledWith("REC-COPY-9999");
});

it("unlocks sync encryption when submitting the passphrase form via Enter", async () => {
  cloud.status.mockResolvedValue({ configured: true, connected: true, account: "acc-1" });
  cloud.vaultStatus.mockResolvedValue({ state: "locked", keyId: "k1" });
  cloud.unlockVault.mockResolvedValue({ state: "unlocked", keyId: "k1" });
  render(<CloudSettings />);

  const input = await screen.findByLabelText("Sync passphrase");
  fireEvent.change(input, { target: { value: "enter-unlock-pass" } });
  fireEvent.submit(input.closest("form")!);

  await screen.findByText(/End-to-end sync encryption unlocked/);
  expect(cloud.unlockVault).toHaveBeenCalledWith("alipan", "enter-unlock-pass");
});
