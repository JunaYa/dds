import { childSchema, recordSchema, supplySchema, typeSchema, summary, workspaceSchema } from "../domain/model";
import type { Collection, Version } from "./schema";
import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { Button } from "@vita/ui/button";
import { Icons } from "@vita/ui/icons";
import { Input, NativeInput } from "@vita/ui/input";
import { NativeSelect } from "@vita/ui/select";
import { useApp } from "../hooks/useApp";
import { useI18n } from "../i18n/useI18n";
import { isIosApp } from "../components/layout/ios-platform";
import { useCloudSync, type JoinPreview } from "./SyncContext";
import { CloudJoin } from "./CloudJoin";
import { isFreshWorkspace, type JoinChoice } from "./join";
import { beginAuthorization, pollAuthorization, disconnectProvider, cloudStatus, vaultStatus, setupVault, unlockVault, pushCloudBackup, type Provider, type VaultStatus } from "./transport";
import { conflictKey, conflicts, versionKey, materialize } from "./engine";
import { saveBackupFile } from "../backup/files";
import { exportBackup } from "../backup/backup";

import { availableProviders, cloudSyncAvailable, providerDefinition } from "./providers";

export function CloudSettings({ onJoined }: { onJoined?: () => void } = {}) {
  const { tr } = useI18n();
  if (!cloudSyncAvailable()) return <p>{tr("Cloud sync is unavailable in this version. You can export and restore backups.")}</p>;
  if (!isTauri()) return <p>{tr("Cloud sync is available in the installed app.")}</p>;
  return <InstalledCloudSettings onJoined={onJoined} />;
}

function InstalledCloudSettings({ onJoined }: { onJoined?: () => void }) {
  const { data, session } = useApp();
  const { tr } = useI18n();
  const sync = useCloudSync();
  const [provider, setProvider] = useState<Provider>(sync.binding?.provider ?? (isIosApp() ? "icloud" : "alipan"));
  const definition = providerDefinition(provider);
  const [ready, setReady] = useState(false);
  const [configured, setConfigured] = useState(true);
  const [account, setAccount] = useState("");
  const [vault, setVault] = useState<VaultStatus["state"]>("unsupported");
  const [passphrase, setPassphrase] = useState("");
  const [recoveryCode, setRecoveryCode] = useState("");
  const [copiedCode, setCopiedCode] = useState(false);
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [vaultBusy, setVaultBusy] = useState(false);
  const [backupBusy, setBackupBusy] = useState(false);
  const [backupNotice, setBackupNotice] = useState("");
  const [authDone, setAuthDone] = useState<{ provider: Provider; seq: number } | null>(null);
  const [error, setError] = useState("");
  const [authorizing, setAuthorizing] = useState(false);
  const [authorization, setAuthorization] = useState<{ url: string; expiresAt: number } | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [joinPreview, setJoinPreview] = useState<JoinPreview | null>(null);
  const [checking, setChecking] = useState(false);
  const [replaceConfirmed, setReplaceConfirmed] = useState(false);
  const [choices, setChoices] = useState<Record<string, string>>({});
  const formatError = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

  useEffect(() => () => {
    if (copyTimer.current) clearTimeout(copyTimer.current);
  }, []);

  useEffect(() => {
    let disposed = false;
    setReady(false); setConfigured(true); setAccount(""); setVault("unsupported");
    setError(""); setConfirmed(false); setPassphrase(""); setRecoveryCode(""); setCopiedCode(false); setBackupNotice("");
    void cloudStatus(provider).then(async status => {
      if (disposed) return;
      setConfigured(status.configured);
      setAccount(status.account ?? "");
      if (status.connected) {
        try {
          const info = await vaultStatus(provider);
          if (!disposed) setVault(info.state);
        } catch (cause) {
          if (!disposed) setError(formatError(cause));
        }
      }
      if (!disposed) setReady(status.connected);
    }).catch(cause => { if (!disposed) setError(formatError(cause)); });
    return () => { disposed = true; };
  }, [provider]);

  useEffect(() => {
    if (!authDone || authDone.provider !== provider) return;
    let disposed = false;
    void Promise.all([cloudStatus(provider), vaultStatus(provider)]).then(([status, info]) => {
      if (disposed) return;
      setConfigured(status.configured);
      if (status.account) setAccount(status.account);
      setVault(info.state);
    }).catch(cause => { if (!disposed) setError(formatError(cause)); });
    return () => { disposed = true; };
  }, [authDone, provider]);

  useEffect(() => {
    if (!authorization) return;
    const pollDelay = definition.authorization === "webview" ? 1000 : 3000;
    let disposed = false, timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        if (Date.now() >= authorization.expiresAt * 1000) {
          throw Error(definition.authorization === "webview" ? "Web login expired" : "Authorization code expired");
        }
        const connected = await pollAuthorization(provider);
        if (disposed) return;
        if (connected) {
          setAuthorization(null);
          setReady(true);
          setAuthDone(previous => ({ provider, seq: (previous?.seq ?? 0) + 1 }));
        }
        else timer = setTimeout(poll, pollDelay);
      } catch (cause) { if (!disposed) { setError(formatError(cause)); setAuthorization(null); } }
    };
    timer = setTimeout(poll, pollDelay);
    return () => { disposed = true; clearTimeout(timer); };
  }, [authorization, provider, definition.authorization]);

  const activeAccount = account || (sync.binding?.provider === provider ? sync.binding.account : "");
  const pending = data?.sync ? conflicts(data.sync) : [];
  let needsReview = pending.length > 0;
  if (data?.sync && !needsReview) {
    try { materialize(data, data.sync); } catch { needsReview = true; }
  }

  const handleSetPassphrase = async () => {
    if (vaultBusy || passphrase.trim().length < 8) return;
    setVaultBusy(true); setError("");
    try {
      const result = await setupVault(provider, passphrase);
      setVault(result.state);
      setPassphrase("");
      if (result.recoveryCode) setRecoveryCode(result.recoveryCode);
    } catch (cause) { setError(formatError(cause)); }
    finally { setVaultBusy(false); }
  };

  const handleGenerateRecoveryCode = async () => {
    if (vaultBusy) return;
    setVaultBusy(true); setError("");
    try {
      const result = await setupVault(provider);
      setVault(result.state);
      setPassphrase("");
      if (result.recoveryCode) setRecoveryCode(result.recoveryCode);
    } catch (cause) { setError(formatError(cause)); }
    finally { setVaultBusy(false); }
  };

  const handleUnlockVault = async () => {
    if (vaultBusy || !passphrase.trim()) return;
    setVaultBusy(true); setError("");
    try {
      const result = await unlockVault(provider, passphrase);
      setVault(result.state);
      setPassphrase("");
    } catch (cause) { setError(formatError(cause)); }
    finally { setVaultBusy(false); }
  };

  const handleCopyRecoveryCode = async () => {
    if (!recoveryCode) return;
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(recoveryCode);
      setCopiedCode(true);
      if (copyTimer.current) clearTimeout(copyTimer.current);
      copyTimer.current = setTimeout(() => setCopiedCode(false), 2000);
    } catch {
      setError(tr("Could not copy. Select and copy the code manually."));
    }
  };

  const enableHint = !configured ? ""
    : !ready ? tr("Connect your cloud account first.")
    : vault === "uninitialized" ? tr("Set up sync encryption passphrase before syncing")
    : vault === "locked" ? tr("Sync encryption is locked. Enter your passphrase to unlock")
    : "";

  const activeSyncSection = sync.binding ? (
    <section className="settings-section">
      <div className="cloud-section-head">
        <h2>{tr("Automatic sync")}</h2>
        <span role="status" className="cloud-state" data-tone={sync.busy ? "busy" : "ok"}>
          {sync.busy ? <Icons.refreshCw aria-hidden="true" /> : <Icons.checkCircle aria-hidden="true" />}
          {tr(sync.busy ? "Syncing…" : "Enabled")}
        </span>
      </div>
      {sync.lastSync && <p className="cloud-meta">{tr("Last sync")}: {new Date(sync.lastSync).toLocaleString()}</p>}
      {session && <p>{tr("Finish the current timer before syncing.")}</p>}
      <div className="cloud-actions">
        <Button type="button" disabled={sync.busy || !!session} onClick={() => void sync.sync()}>{tr("Sync now")}</Button>
        <Button type="button" variant="outline" onClick={sync.disable}>{tr("Pause sync")}</Button>
      </div>
      <p>{tr("Changes sync while the app is open and when it returns to the foreground. Offline changes are kept and retried automatically.")}</p>
    </section>
  ) : null;

  const finishJoin = () => { setJoinPreview(null); setConfirmed(false); onJoined?.(); };
  const startJoin = async (preview: JoinPreview, choice: JoinChoice) => {
    setChecking(true);
    try { if (await sync.join(preview, choice)) finishJoin(); }
    finally { setChecking(false); }
  };
  const checkCloud = async () => {
    setChecking(true); setConfirmed(false);
    try {
      const preview = await sync.preview(provider);
      if (!preview || !data) return;
      // A device without its own data adopts the cloud directly: there is nothing to combine.
      if (preview.cloudChildren.length && isFreshWorkspace(data)) {
        if (await sync.join(preview, { mode: "replace" })) finishJoin();
        return;
      }
      setJoinPreview(preview);
    } finally { setChecking(false); }
  };
  const fresh = !!data && isFreshWorkspace(data);
  const cancelJoin = () => { setJoinPreview(null); setConfirmed(false); };
  const joinStep = joinPreview && (joinPreview.cloudChildren.length && data?.children.length
    ? <CloudJoin preview={joinPreview} onDone={finishJoin} onCancel={cancelJoin} />
    : <>
      {fresh || !data?.children.length
        ? <p>{tr("The cloud has no data yet. Records you create on this device will be uploaded.")}</p>
        : <label className="backup-confirm">
          <NativeInput type="checkbox" checked={confirmed} onChange={event => setConfirmed(event.target.checked)} />
          <span>{tr("Upload this device’s records to this account and merge changes from my other devices.")}</span>
        </label>}
      <div className="cloud-actions">
        <Button type="button" disabled={checking || sync.busy || !!session || (!fresh && !!data?.children.length && !confirmed)} onClick={() => void startJoin(joinPreview, { mode: "merge", targets: {} })}>
          {tr("Start sync")}
        </Button>
        <Button type="button" variant="outline" disabled={checking} onClick={cancelJoin}>{tr("Cancel")}</Button>
      </div>
    </>);

  const enableSyncSection = !sync.binding ? (
    <section className="settings-section">
      <div className="cloud-section-head">
        <h2>{tr("Automatic sync")}</h2>
        <span className="cloud-state" data-tone="muted">
          <Icons.minus aria-hidden="true" />
          {tr("Not enabled")}
        </span>
      </div>
      {enableHint && <p>{enableHint}</p>}
      {session && <p>{tr("Finish the current timer before syncing.")}</p>}
      {joinStep || <div className="cloud-actions">
        <Button type="button" disabled={!ready || checking || !!session || sync.busy || vault === "uninitialized" || vault === "locked"} onClick={() => void checkCloud()}>
          {tr("Next")}
        </Button>
      </div>}
      {checking && <p role="status">{tr("Checking cloud data…")}</p>}
      <p>{tr("Changes sync while the app is open and when it returns to the foreground. Offline changes are kept and retried automatically.")}</p>
    </section>
  ) : null;

  const accountConnecting = !ready && (authorizing || !!authorization);
  const accountTone = ready ? "ok" : accountConnecting ? "busy" : "muted";
  const accountStateLabel = ready ? "Connected" : accountConnecting ? "Connecting…" : "Not connected";
  const vaultStateLabel = vault === "unlocked" ? "Unlocked" : vault === "locked" ? "Locked" : "Setup required";

  return <div className="settings-page cloud-settings">
    {(error || sync.error) && <p role="alert" className="cloud-alert">{tr(error || sync.error)}</p>}
    {activeSyncSection}
    <section className="settings-section">
      <div className="cloud-section-head">
        <h2>{tr("Cloud sync")}</h2>
        <span className="cloud-state" data-tone={accountTone}>
          {ready ? <Icons.checkCircle aria-hidden="true" />
            : accountConnecting ? <Icons.refreshCw aria-hidden="true" />
            : <Icons.unlink aria-hidden="true" />}
          {tr(accountStateLabel)}
        </span>
      </div>
      {!sync.binding && <p>{tr("Sync child profiles, records, photos, record types and supplies. Timers and device preferences stay on this device.")}</p>}
      <label className="form-field">
        <span>{tr("Cloud service")}</span>
        <NativeSelect value={provider} disabled={!!sync.binding || authorizing || !!authorization} onChange={event => setProvider(event.target.value as Provider)}>
          {availableProviders(isIosApp()).map(id => <option key={id} value={id}>{tr(providerDefinition(id).label)}</option>)}
        </NativeSelect>
      </label>
      {!sync.binding && <p>{tr("Devices using the same cloud account sync together. iCloud and Alipan do not sync with each other.")}</p>}
      {!configured && <p role="status">{tr(definition.setupMessage)}</p>}
      {!sync.binding && definition.authorizationNote && <p>{tr(definition.authorizationNote)}</p>}
      {!sync.binding && !authorization && ((definition.authorization !== "system" && configured) || (definition.authorization === "system" && !ready)) && (
        <div className="cloud-actions">
          {definition.authorization !== "system" && configured && (
            <Button type="button" variant={ready ? "outline" : "default"} disabled={authorizing} onClick={async () => {
              setAuthorizing(true); setError("");
              try { setAuthorization(await beginAuthorization(provider)); }
              catch (cause) { setError(String(cause)); }
              finally { setAuthorizing(false); }
            }}>{tr(ready ? definition.reconnectLabel : definition.connectLabel)}</Button>
          )}
          {definition.authorization === "system" && !ready && (
            <Button type="button" variant="outline" onClick={async () => {
              try {
                const status = await cloudStatus(provider);
                setAccount(status.account ?? "");
                if (status.connected) {
                  const info = await vaultStatus(provider);
                  setVault(info.state);
                }
                setReady(status.connected);
                setError("");
              } catch (cause) { setError(formatError(cause)); }
            }}>{tr(definition.connectLabel)}</Button>
          )}
          {definition.authorization !== "system" && ready && (
            <Button type="button" variant="outline" onClick={async () => {
              try {
                await disconnectProvider(provider);
                setReady(false);
                setVault("disconnected");
                setAccount("");
                setPassphrase("");
                setRecoveryCode("");
                setCopiedCode(false);
                setBackupNotice("");
              } catch (cause) { setError(formatError(cause)); }
            }}>{tr(definition.disconnectLabel)}</Button>
          )}
        </div>
      )}
      {authorization && <div className="cloud-authorization">
        {definition.authorization === "qr" && <>
          <p>{tr(definition.qrInstruction ?? "")}</p>
          <img src={authorization.url} alt={tr(definition.qrLabel ?? definition.label)} width={220} height={220} referrerPolicy="no-referrer" />
        </>}
        {definition.authorization === "webview" && <p role="status">{tr(definition.webviewInstruction ?? "")}</p>}
        <Button type="button" variant="outline" onClick={() => setAuthorization(null)}>{tr("Cancel")}</Button>
      </div>}
    </section>

    {ready && (vault === "uninitialized" || vault === "locked" || vault === "unlocked") && (
      <section className="settings-section">
        <div className="cloud-section-head">
          <h2>{tr("End-to-end encryption")}</h2>
          {vault !== "unlocked" && (
            <span className="cloud-state" data-tone="warn">
              {vault === "locked" ? <Icons.lock aria-hidden="true" /> : <Icons.keyRound aria-hidden="true" />}
              {tr(vaultStateLabel)}
            </span>
          )}
        </div>
        {vault === "uninitialized" && <>
          <p>{tr("End-to-end encryption protects your cloud data in Little-days/App so other apps cannot read it. Set a sync passphrase or generate a recovery code.")}</p>
          <div className="cloud-actions">
            <Button type="button" disabled={vaultBusy} onClick={() => void handleGenerateRecoveryCode()}>{tr("Generate recovery code")}</Button>
          </div>
          <p className="cloud-divider">{tr("Or set your own passphrase")}</p>
          <form className="cloud-form" onSubmit={event => { event.preventDefault(); void handleSetPassphrase(); }}>
            <label className="form-field">
              <span>{tr("Sync passphrase")}</span>
              <Input type="password" autoComplete="new-password" enterKeyHint="done" value={passphrase} onChange={event => setPassphrase(event.target.value)} placeholder={tr("At least 8 characters")} />
            </label>
            <div className="cloud-actions">
              <Button type="submit" variant="outline" disabled={vaultBusy || passphrase.trim().length < 8}>{tr("Set encryption passphrase")}</Button>
            </div>
          </form>
        </>}
        {vault === "locked" && <>
          <p>{tr("Cloud data is encrypted. Enter your sync passphrase or recovery code to unlock it on this device.")}</p>
          <form className="cloud-form" onSubmit={event => { event.preventDefault(); void handleUnlockVault(); }}>
            <label className="form-field">
              <span>{tr("Sync passphrase")}</span>
              <Input type="password" autoComplete="current-password" enterKeyHint="done" value={passphrase} onChange={event => setPassphrase(event.target.value)} placeholder={tr("Passphrase or recovery code")} />
            </label>
            <div className="cloud-actions">
              <Button type="submit" disabled={vaultBusy || !passphrase.trim()}>{tr("Unlock sync encryption")}</Button>
            </div>
          </form>
        </>}
        {vault === "unlocked" && <>
          <p role="status" className="cloud-status-text">
            <Icons.shield aria-hidden="true" />
            {tr("End-to-end sync encryption unlocked")}
          </p>
          {recoveryCode && (
            <div className="cloud-recovery-box" role="status">
              <p>{tr("Save this recovery code; you will need it on other devices")}</p>
              <code className="cloud-recovery-code">{recoveryCode}</code>
              <div className="cloud-actions">
                <Button type="button" variant="outline" onClick={() => void handleCopyRecoveryCode()}>
                  {tr(copiedCode ? "Copied" : "Copy recovery code")}
                </Button>
              </div>
            </div>
          )}
        </>}
      </section>
    )}

    {enableSyncSection}

    <section className="settings-section">
      <h2>{tr("Backup and restore")}</h2>
      <p>{tr("Cloud sync is not a backup. Deletions sync too; export a backup before major changes.")}</p>
      {backupNotice && <p role="status" className="cloud-status-text">{backupNotice}</p>}
      <div className="cloud-actions">
        {ready && vault === "unlocked" && data && activeAccount && (
          <Button type="button" variant="outline" disabled={backupBusy} onClick={async () => {
            setBackupBusy(true); setError(""); setBackupNotice("");
            try {
              const res = await pushCloudBackup(provider, activeAccount, exportBackup(data));
              setBackupNotice(`${tr("Encrypted backup saved to Little-days/Backups")}: ${res.name}`);
            } catch (cause) { setError(formatError(cause)); }
            finally { setBackupBusy(false); }
          }}>{tr("Upload encrypted backup to cloud")}</Button>
        )}
        {data && (
          <Button type="button" variant="outline" onClick={async () => {
            try { await saveBackupFile(exportBackup(data)); }
            catch { setError(tr("Could not export. Please try again.")); }
          }}>{tr("Export backup")}</Button>
        )}
        <Button type="button" variant="outline" onClick={async () => {
          try {
            const previous = localStorage.getItem("little-days.before-sync.v1");
            if (!previous) { setError(tr("No pre-sync recovery copy is available yet.")); return; }
            await saveBackupFile(exportBackup(workspaceSchema.parse(JSON.parse(previous))));
          } catch { setError(tr("Could not export. Please try again.")); }
        }}>{tr("Export pre-sync recovery copy")}</Button>
      </div>
    </section>

    {pending.length > 0 && <section className="settings-section">
      <h2>{tr("Review conflicting changes")}</h2>
      <p>{tr("Both versions are retained. Select the version to keep for each item.")}</p>
      {pending.map(entry => <fieldset className="sync-conflict" key={conflictKey(entry)}>
        <legend>{tr(({ children: "Child", types: "Record types", records: "Records", supplies: "Supplies" })[entry.collection])}</legend>
        {entry.versions.map((version, index) => <label key={`${version.device}:${version.sequence}`}>
          <NativeInput type="radio" name={conflictKey(entry)} checked={choices[conflictKey(entry)] === versionKey(version)} onChange={() => setChoices({ ...choices, [conflictKey(entry)]: versionKey(version) })} />
          <span>{tr("Version")} {index + 1}<VersionPreview collection={entry.collection} value={version.value} /></span>
        </label>)}
      </fieldset>)}
      <div className="cloud-actions">
        <Button type="button" disabled={sync.busy || !!session || pending.some(entry => !entry.versions.some(version => versionKey(version) === choices[conflictKey(entry)]))} onClick={() => void sync.resolve(choices)}>{tr("Apply selected versions")}</Button>
      </div>
    </section>}

    {needsReview && <section className="settings-section">
      <label className="backup-confirm">
        <NativeInput type="checkbox" checked={replaceConfirmed} onChange={event => setReplaceConfirmed(event.target.checked)} />
        <span>{tr("Replace all received cloud changes with this device’s current data.")}</span>
      </label>
      <div className="cloud-actions">
        <Button type="button" variant="outline" disabled={!replaceConfirmed || sync.busy || !!session} onClick={() => void sync.resolve({}, true)}>{tr("Keep this device’s data")}</Button>
      </div>
    </section>}
  </div>;
}

function VersionPreview({ collection, value }: { collection: Collection; value: Version["value"] }) {
  const { data } = useApp();
  const { tr } = useI18n();
  if (value === null) return <p>{tr("Deleted")}</p>;
  if (collection === "children") {
    const child = childSchema.parse(value);
    return <p>{child.name} · {child.birthday}</p>;
  }
  if (collection === "types") {
    const type = typeSchema.parse(value);
    return <p>{type.name}<br />{type.fields.map(field => field.label).join(" · ")}</p>;
  }
  if (collection === "supplies") {
    const supply = supplySchema.parse(value);
    return <p>{supply.name} · {supply.stock} {supply.unit}</p>;
  }
  const record = recordSchema.parse(value);
  const type = data?.types.find(type => type.id === record.type);
  const child = data?.children.find(child => child.id === record.child);
  return <p>{child?.name} · {record.time.replace("T", " ")}<br />
    {type ? summary(record, type, tr) : tr("Records")}<br />{record.note}
    {!!record.photos?.length && <span> · {tr("Photos")}: {record.photos.length}</span>}
  </p>;
}
