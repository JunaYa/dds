import { Button } from "@vita/ui/button";
import { useApp } from "../../hooks/useApp";
import { useI18n } from "../../i18n/useI18n";
import { RecordRow } from "./RecordRow";

const preview = 3;

export function TodayRecords() {
  const { tr } = useI18n();
  const { childRecords, day, setPage } = useApp();
  const today = childRecords
    .filter(record => record.time.startsWith(day))
    .sort((a, b) => b.time.localeCompare(a.time));
  return (
    <section className="log today-records" aria-labelledby="today-records-title">
      <div className="section-heading">
        <h2 id="today-records-title">{tr("Today’s records")}</h2>
        <span>
          {today.length === 1 ? tr("1 record") : tr("{count} records", { count: today.length })}
        </span>
      </div>
      {today.length ? (
        <div className="record-timeline">
          {today.slice(0, preview).map(record => <RecordRow key={record.id} record={record} />)}
        </div>
      ) : (
        <p className="today-records-empty">{tr("No records yet today.")}</p>
      )}
      <Button variant="outline" className="today-records-all" onClick={() => setPage("Records")}>
        {tr("See all records")}
      </Button>
    </section>
  );
}
