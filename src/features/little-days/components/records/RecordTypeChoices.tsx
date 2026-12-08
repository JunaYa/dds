import { useId, type ReactNode } from "react";
import { Button } from "@vita/ui/button";
import { type RecordType } from "../../domain/model";
import { useApp } from "../../hooks/useApp";
import { useI18n } from "../../i18n/useI18n";
import { typeName } from "../../i18n/record-labels";
import { RecordTypeIcon } from "./RecordTypeIcon";

export function RecordTypeChoices({ onPick, types: shown, detail }: {
  onPick?: (type: RecordType) => void;
  /** Defaults to every configured type. */
  types?: RecordType[];
  /** Secondary line under the name, announced as the button's description. */
  detail?: (type: RecordType) => ReactNode;
}) {
  const { tr } = useI18n();
  const { types, openRecord } = useApp();
  const id = useId();
  return <div className="focus-types">
    {(shown ?? types).map(type => {
      const extra = detail?.(type);
      const name = typeName(type, tr);
      return (
        <Button unstyled key={type.id} onClick={() => (onPick ?? openRecord)(type)}
          aria-label={extra ? name : undefined}
          aria-describedby={extra ? `${id}-${type.id}` : undefined}>
          <RecordTypeIcon type={type} />
          <span>{name}</span>
          {extra && <small id={`${id}-${type.id}`} className="focus-type-detail">{extra}</small>}
        </Button>
      );
    })}
  </div>;
}
