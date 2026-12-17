import { AudioProvider } from "~/audio/AudioProvider";
import { ListeningHub, ListeningLauncher } from "./listening/Listening";
import { SiriRecordReceiver } from "./siri/SiriRecordReceiver";
import { RecentRecordBridge } from "./widget/RecentRecordBridge";
import { useIosModalInteraction } from "./components/layout/use-ios-modal-interaction";
import { OverlayProvider } from "@vita/ui/overlay";
import { isIosApp } from "./components/layout/ios-platform";
import { SyncProvider } from "./sync/SyncProvider";
import { CloudSettings } from "./sync/CloudSettings";
import { cloudSyncAvailable } from "./sync/providers";
import { HapticFeedback } from "./haptics/HapticFeedback";
import { SharedBackupReceiver } from "./backup/SharedBackupReceiver";
import { Button } from "@vita/ui/button";
import { LocaleProvider } from "./i18n/LocaleProvider";
import { useI18n } from "./i18n/useI18n";
import { ThemeProvider } from "./state/ThemeProvider";
import { Settings } from "./pages/Settings";
import Focus from "./pages/Focus";
import { WorkspaceProvider } from "./state/WorkspaceProvider";
import { useApp } from "./hooks/useApp";
import { ChildForm } from "./components/children/ChildForm";
import { SaveError } from "./components/common/SaveError";
import { Icon } from "./components/common/Icon";
import { QuickRecordProvider } from "./quick-record/QuickRecordProvider";
import { QuickRecordOverlay } from "./quick-record/QuickRecordOverlay";

function Workspace() {
  const { tr } = useI18n();
  const { data, activeChild, page, setPage } = useApp();
  if (!activeChild && ["Settings", "Appearance", "Interaction", "Backup", "Storage", "Cloud"].includes(page))
    return (
      <main className="onboarding onboarding-settings">
        <Button
          unstyled
          className="settings-back"
          onClick={() => setPage("Records")}
        >
          {tr("← Back")}
        </Button>
        <h1>{tr(page === "Cloud" ? "Cloud sync" : "Settings")}</h1>
        {page === "Cloud" ? <CloudSettings onJoined={() => setPage("Records")} /> : <Settings section={page === "Settings" ? undefined : page as "Appearance" | "Interaction" | "Backup" | "Storage"} />}
      </main>
    );
  if (!data)
    return (
      <main className="onboarding">
        <h1>{tr("Your records are still on this device.")}</h1>
        <SaveError />
        <Button unstyled onClick={() => location.reload()}>
          {tr("Try again")}
        </Button>
      </main>
    );
  if (!activeChild)
    return (
      <main className="onboarding">
        <Button
          unstyled
          className="onboarding-settings-link"
          onClick={() => setPage("Settings")}
        >
          {tr("Settings")}
        </Button>
        <Icon name="leaf" size={36} />
        <p className="eyebrow">LITTLE DAYS</p>
        <h1>{tr("A little less to remember.")}</h1>
        <p>
          {tr(
            "Start with your child. Keep feeding, sleep, changes, and the little things together.",
          )}
        </p>
        <SaveError />
        <ChildForm />
        <section className="onboarding-restore" aria-labelledby="onboarding-restore-title">
          <h2 id="onboarding-restore-title">{tr("Already have data?")}</h2>
          <div className="onboarding-restore-actions">
            {cloudSyncAvailable() && (
              <Button variant="outline" onClick={() => setPage("Cloud")}>
                {tr("Sync from cloud")}
              </Button>
            )}
            <Button variant="outline" onClick={() => setPage("Backup")}>
              {tr("Restore from a backup file")}
            </Button>
          </div>
        </section>
        <ListeningLauncher />
        <p className="privacy-note">
          {tr("Saved only on this device. No account needed.")}
        </p>
      </main>
    );
  return <Focus />;
}
export default function LittleDays() {
  useIosModalInteraction();
  return (
    <OverlayProvider platform={isIosApp() ? "ios" : "default"}>
    <LocaleProvider>
      <ThemeProvider>
      <AudioProvider>
        <WorkspaceProvider>
          <SyncProvider>
          <QuickRecordProvider>
            <HapticFeedback />
            <SharedBackupReceiver />
            <SiriRecordReceiver />
            <RecentRecordBridge />
            <Workspace />
            <QuickRecordOverlay />
            <ListeningHub />
          </QuickRecordProvider>
          </SyncProvider>
        </WorkspaceProvider>
      </AudioProvider>
      </ThemeProvider>
    </LocaleProvider>
    </OverlayProvider>
  );
}
