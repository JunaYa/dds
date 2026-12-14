import { Button } from "@vita/ui/button";
import { Dialog, DialogPopup, DialogTitle, DialogTrigger } from "@vita/ui/dialog";
import policyUrl from "../../../../../website/privacy.html?url&no-inline";
import { useI18n } from "../i18n/useI18n";

export function PrivacyPolicyLink() {
  const { locale, tr } = useI18n();
  const title = tr("Privacy policy");
  return (
    <Dialog>
      <DialogTrigger render={<Button variant="outline" />}>{title}</DialogTrigger>
      <DialogPopup className="w-full max-w-xl" closeLabel={tr("Close dialog")}>
        <DialogTitle>{title}</DialogTitle>
        <iframe
          className="h-[min(65dvh,36rem)] w-full rounded-md"
          sandbox=""
          src={policyUrl + "#" + locale}
          title={title}
        />
      </DialogPopup>
    </Dialog>
  );
}
