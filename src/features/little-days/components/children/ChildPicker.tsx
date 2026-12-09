import { NativeSelect } from "@vita/ui/select";
import { useI18n } from "../../i18n/useI18n";
import { useApp } from "../../hooks/useApp";
import { age } from "../../domain/model";
import { formatHundredDayCountdown } from "../../domain/age";

export function ChildPicker() {
  const { tr } = useI18n();
  const a = useApp();
  return (
    <div className="child-picker">
      <label>
        <NativeSelect
          aria-label={tr("Child")}
          value={a.child}
          onChange={(e) => a.setChild(e.target.value)}
        >
          {a.children.map((c) => {
            const on = new Date(`${a.day}T12:00`);
            const countdown = formatHundredDayCountdown(c.birthday, on, tr);
            return (
              <option key={c.id} value={c.id}>
                {c.name} · {age(c.birthday, on, tr)}{countdown ? ` · ${countdown}` : ""}
              </option>
            );
          })}
        </NativeSelect>
      </label>
    </div>
  );
}
