import { Button } from "@vita/ui/button";
import { Icon } from "../components/common/Icon";
import { useI18n } from "../i18n/useI18n";

/** A compact stand-in for the assistant that opens it in the capture panel. */
export function RecordAssistantEntry({ onOpen }: { onOpen: () => void }) {
  const { tr } = useI18n();
  return (
    <Button variant="outline" className="assistant-entry" onClick={onOpen}>
      <span className="assistant-badge" aria-hidden="true"><Icon name="spark" size={19} /></span>
      <span className="assistant-entry-text">
        <strong>{tr("AI entry")}</strong>
        <span>{tr("Say or type what happened")}</span>
      </span>
      <Icon name="mic" size={19} />
    </Button>
  );
}
