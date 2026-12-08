import { Button } from "@vita/ui/button";
import { useI18n } from "../../i18n/useI18n";
import { useApp } from "../../hooks/useApp";
import type { Page } from "../../state/workspace-types";
import { Icon } from "../common/Icon";

const pages: { page: Page; icon: string }[] = [
  { page: "Today", icon: "book" },
  { page: "Records", icon: "list" },
  { page: "Supplies", icon: "box" },
  { page: "Record types", icon: "spark" },
  { page: "My", icon: "settings" },
];

export function PageNavigation({ onNavigate }: { onNavigate?: () => void }) {
  const { tr } = useI18n();
  const { page: current, setPage } = useApp();
  return (
    <nav className="page-navigation" aria-label={tr("Main navigation")}>
      {pages.map(({ page, icon }) => (
        <Button
          unstyled
          type="button"
          key={tr(page === "My" ? "Profile" : page)}
          className={current === page ? "active" : undefined}
          aria-current={current === page ? "page" : undefined}
          onClick={() => {
            setPage(page);
            onNavigate?.();
          }}
        >
          <Icon name={icon} />
          {tr(page === "My" ? "Profile" : page)}
        </Button>
      ))}
    </nav>
  );
}
