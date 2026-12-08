import { isProfileDetail } from "../state/page-routing";
import { useI18n } from "../i18n/useI18n";
import { Settings } from "./Settings";
import { Analysis } from "./Analysis";
import { My } from "./My";
import { Shell } from "../components/layout/Shell";
import { RecordTypeChoices } from "../components/records/RecordTypeChoices";
import { Log } from "../components/records/Log";
import { LogTools } from "../components/records/LogTools";
import { useApp } from "../hooks/useApp";
import { RecordAssistant } from "../ai/RecordAssistant";
import { TodayRecords } from "../components/records/TodayRecords";
import { RecordAssistantEntry } from "../ai/RecordAssistantEntry";
import { useRecordCapture } from "../components/layout/record-capture";
import { useState } from "react";
import { Button } from "@vita/ui/button";
import type { RecordType } from "../domain/model";
import { commonTypes, lastRecordTimes, shiftDay } from "../domain/common-types";

export default function Focus() {
  const a = useApp();
  return (
    <Shell>
      {a.page === "Today" ? (
        <Today />
      ) : a.page === "Records" ? (
        <div className="journal">
          <LogTools />
          <Log title="Records" />
        </div>
      ) : a.page === "Analysis" ? (
        <Analysis />
      ) : a.page === "My" || isProfileDetail(a.page) ? (
        <My />
      ) : (
        <Settings />
      )}
    </Shell>
  );
}

// Rendered inside Shell so it can read the capture panel Shell provides.
function Today() {
  const { tr, locale } = useI18n();
  const { types, childRecords, day } = useApp();
  const capture = useRecordCapture();
  const [expanded, setExpanded] = useState(false);
  const latest = lastRecordTimes(childRecords);
  const yesterday = shiftDay(day, -1);
  const lastTime = (type: RecordType) => {
    const time = latest.get(type.id);
    if (!time) return tr("Not yet");
    const date = time.slice(0, 10);
    const clock = time.slice(11, 16);
    if (date === day) return clock;
    if (date === yesterday) return tr("Yesterday {time}", { time: clock });
    return new Date(`${date}T12:00`).toLocaleDateString(locale, { month: "numeric", day: "numeric" });
  };
  const showAll = expanded && !capture;
  return (
    <div className="journal">
      {capture ? <RecordAssistantEntry onOpen={capture} /> : <RecordAssistant />}
      <section className="quick-records" aria-labelledby="quick-records-title">
        <div className="section-heading">
          <h2 id="quick-records-title">{tr("Capture a little moment")}</h2>
          {types.length > 4 && (
            <Button variant="ghost" size="sm" className="quick-records-more"
              aria-expanded={capture ? undefined : expanded}
              onClick={() => capture ? capture() : setExpanded(open => !open)}>
              {tr(showAll ? "Show fewer types" : "More types")}
            </Button>
          )}
        </div>
        <RecordTypeChoices types={showAll ? types : commonTypes(types, childRecords, day)} detail={lastTime} />
      </section>
      <TodayRecords />
    </div>
  );
}
