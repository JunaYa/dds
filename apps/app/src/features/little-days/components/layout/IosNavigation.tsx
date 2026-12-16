import { useOpenOverlay } from "./use-open-overlay";
import { isProfileDetail } from "../../state/page-routing";
import { useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { Sheet, SheetPopup, SheetTitle, SheetDescription } from "@vita/ui/sheet";
import { type RecordType } from "../../domain/model";
import { RecordTypeChoices } from "../records/RecordTypeChoices";
import { RecordAssistant } from "../../ai/RecordAssistant";
import { ThemeContext } from "../../state/ThemeContext";
import { Button } from "@vita/ui/button";
import { Icons } from "@vita/ui/icons";
import { useApp } from "../../hooks/useApp";
import { useI18n } from "../../i18n/useI18n";

import { useSystemTabs, type SystemTab } from "./use-system-tabs";
import { ChildPicker } from "../children/ChildPicker";
import { getMiniPlayer, openPlayer, subscribeMiniPlayer } from "../../listening/listening-events";

const tabs = [
  { page: "Records", label: "Records", icon: Icons.list },
  { page: "Analysis", label: "Analysis", icon: Icons.barChart3 },
] as const;

// Profile is a secondary page on iOS; leaving it returns to the tab it was opened from.
let lastTab: SystemTab = "Records";

/** Sticky header: child picker plus the profile entry (or a back button on Profile). */
export function IosProfileBar() {
  const { tr } = useI18n();
  const { page, setPage } = useApp();
  const profile = page === "My" || isProfileDetail(page);
  return (
    <div className="ios-profile">
      <div className="ios-profile-content">
        {profile && <Button variant="ghost" size="icon" className="ios-profile-back"
          aria-label={tr("Back")} onClick={() => setPage(lastTab)}>
          <Icons.chevronLeft aria-hidden="true" />
        </Button>}
        <ChildPicker />
        {!profile && <Button variant="outline" size="icon" className="ios-profile-entry"
          aria-label={tr("Profile")} onClick={() => setPage("My")}>
          <Icons.user aria-hidden="true" />
        </Button>}
      </div>
    </div>
  );
}

export function IosNavigation() {
  const { tr } = useI18n();
  const theme = useContext(ThemeContext)?.resolved;
  const { page, setPage, modal, nursingOpen, openRecord } = useApp();
  const [choosing, setChoosing] = useState(false);
  const pending = useRef<RecordType | null>(null);
  const selected: SystemTab = page === "Records" || page === "Analysis" ? page : lastTab;
  useEffect(() => { lastTab = selected; }, [selected]);
  const overlayOpen = useOpenOverlay();
  const profile = page === "My" || isProfileDetail(page);
  // Dialogs render inside the WebView, under native chrome: hide the player too.
  const covered = overlayOpen || modal !== null || nursingOpen || choosing || pending.current !== null;
  const blocked = covered || profile;
  const player = useSyncExternalStore(subscribeMiniPlayer, getMiniPlayer);
  const destination = page === "My" ? "My" : selected;
  useLayoutEffect(() => {
    window.scrollTo(0, 0);
  }, [destination]);
  const native = useSystemTabs(selected, tabs.map(tab => tr(tab.label)), blocked, setPage, theme, {
    title: tr("New record"),
    onAdd: () => setChoosing(true),
  }, covered ? undefined : {
    title: player.title ?? tr("Not playing"), playing: player.playing, canPlay: player.canPlay,
    openLabel: tr("Open player"), playLabel: tr("Play"), pauseLabel: tr("Pause"),
    onOpen: openPlayer, onToggle: player.toggle,
  });
  return (
    <>
    <nav className="ios-bottom-navigation" aria-label={tr("Main navigation")}
      hidden={blocked || native} data-native={native || undefined}>
      {tabs.map(({ page: target, label, icon: TabIcon }) => (
        <Button unstyled key={target} aria-current={selected === target ? "page" : undefined}
          onClick={() => setPage(target)}>
          <TabIcon aria-hidden="true" />
          <span>{tr(label)}</span>
        </Button>
      ))}
    </nav>
    <Sheet open={choosing} onOpenChange={setChoosing} onOpenChangeComplete={open => {
      if (!open && pending.current) {
        const type = pending.current;
        pending.current = null;
        openRecord(type);
      }
    }}>
      <SheetPopup side="bottom" className="ios-record-chooser" finalFocus={false}
        closeProps={{ "aria-label": tr("Cancel") }}>
        <SheetTitle>{tr("Capture a little moment")}</SheetTitle>
        <SheetDescription>{tr("Say what happened, or choose a record type.")}</SheetDescription>
        <RecordAssistant embedded onSaved={() => setChoosing(false)} />
        <h3 className="ios-record-chooser-types">{tr("Record type")}</h3>
        <RecordTypeChoices onPick={type => { pending.current = type; setChoosing(false); }} />
      </SheetPopup>
    </Sheet>
    </>
  );
}
