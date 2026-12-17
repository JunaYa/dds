import { useId, useState } from "react";
import { Button } from "@vita/ui/button";
import { NativeInput } from "@vita/ui/input";
import { NativeSelect } from "@vita/ui/select";
import { useApp } from "../hooks/useApp";
import { useI18n } from "../i18n/useI18n";
import { useCloudSync, type JoinPreview } from "./SyncContext";
import { defaultTargets, planCloudJoin, type JoinChoice } from "./join";

const PREVIEW_ACTOR = "00000000-0000-4000-8000-000000000000";

/** Asks how local child profiles combine with the cloud before anything is uploaded. */
export function CloudJoin({ preview, onDone, onCancel }: { preview: JoinPreview; onDone: () => void; onCancel: () => void }) {
  const { data, session } = useApp();
  const { tr } = useI18n();
  const sync = useCloudSync();
  const id = useId();
  const [mode, setMode] = useState<JoinChoice["mode"]>("merge");
  const [targets, setTargets] = useState(() => data ? defaultTargets(data, preview.cloudChildren) : {});
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  if (!data) return null;
  const choice: JoinChoice = mode === "merge" ? { mode, targets } : { mode };
  let planError = "";
  if (mode === "merge") {
    try { planCloudJoin(data, preview.remote, PREVIEW_ACTOR, choice); }
    catch (cause) { planError = cause instanceof Error ? cause.message : String(cause); }
  }
  const merged = data.children.filter(c => targets[c.id]).length;
  const kept = data.children.length - merged;
  const disabled = busy || sync.busy || !!session || !!planError || (mode === "replace" && !confirmed);
  return <div className="cloud-join">
    <p>{tr("Both this device and the cloud have child profiles. Choose how to combine them.")}</p>
    <fieldset className="backup-modes">
      <legend>{tr("How should this device join the cloud?")}</legend>
      <label><NativeInput type="radio" name={`${id}-mode`} checked={mode === "merge"} onChange={() => setMode("merge")} />{tr("Merge this device’s data into the cloud")}</label>
      <label><NativeInput type="radio" name={`${id}-mode`} checked={mode === "replace"} onChange={() => setMode("replace")} />{tr("Use cloud data and replace this device’s data")}</label>
    </fieldset>
    {mode === "merge" ? <>
      {data.children.map(child => {
        const count = data.records.filter(r => r.child === child.id).length;
        return <div className="backup-target" key={child.id}>
          <label htmlFor={`${id}-${child.id}`}>{child.name} · {child.birthday} · {tr("{records} records", { records: count })}</label>
          <NativeSelect id={`${id}-${child.id}`} value={targets[child.id] ?? ""} onChange={event => setTargets({ ...targets, [child.id]: event.target.value })}>
            <option value="">{tr("Keep as a new child")}</option>
            {preview.cloudChildren.map(c => <option key={c.id} value={c.id}>
              {tr("Merge into {name} · {birthday}", { name: c.name, birthday: c.birthday })} ({tr("{records} records", { records: c.records })})
            </option>)}
          </NativeSelect>
        </div>;
      })}
      {!planError && <p>{tr("{merged} children merged into cloud profiles, {kept} kept as new children.", { merged, kept })}</p>}
      {planError && <p role="alert">{tr(planError)}</p>}
    </> : <>
      <p>{tr("This device’s data is saved as a recovery backup first. You can export or restore it in Import and export.")}</p>
      <label className="backup-confirm"><NativeInput type="checkbox" checked={confirmed} onChange={event => setConfirmed(event.target.checked)} />{tr("I confirm replacing this device’s data.")}</label>
    </>}
    {session && <p>{tr("Finish the current timer before syncing.")}</p>}
    <div className="cloud-actions">
      <Button type="button" disabled={disabled} onClick={async () => {
        setBusy(true);
        try { if (await sync.join(preview, choice)) onDone(); }
        finally { setBusy(false); }
      }}>{tr("Start sync")}</Button>
      <Button type="button" variant="outline" disabled={busy} onClick={onCancel}>{tr("Cancel")}</Button>
    </div>
  </div>;
}
