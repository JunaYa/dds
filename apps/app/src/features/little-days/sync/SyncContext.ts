import { createContext, useContext } from "react";
import type { Provider } from "./transport";
import type { SyncState } from "./schema";
import type { CloudChild, JoinChoice } from "./join";
export type Binding = { provider: Provider; account: string };
export type JoinPreview = { provider: Provider; account: string; remote: SyncState; cloudChildren: CloudChild[]; raw: string | null };
export type SyncController = {
  binding: Binding | null; busy: boolean; error: string; lastSync: string;
  preview: (provider: Provider) => Promise<JoinPreview | null>;
  join: (preview: JoinPreview, choice: JoinChoice) => Promise<boolean>;
  disable: () => void; sync: () => Promise<void>;
  resolve: (choices: Record<string, string>, local?: boolean) => Promise<void>;
};
export const SyncContext = createContext<SyncController | null>(null);
export function useCloudSync() {
  const value = useContext(SyncContext);
  if (!value) throw Error("Cloud sync provider is missing");
  return value;
}
