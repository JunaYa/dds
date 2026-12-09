import { isProfileDetail } from "../state/page-routing";
import { Settings } from "./Settings";
import { Analysis } from "./Analysis";
import { My } from "./My";
import { Shell } from "../components/layout/Shell";
import { Log } from "../components/records/Log";
import { LogTools } from "../components/records/LogTools";
import { useApp } from "../hooks/useApp";

export default function Focus() {
  const a = useApp();
  return (
    <Shell>
      {a.page === "Records" ? (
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
