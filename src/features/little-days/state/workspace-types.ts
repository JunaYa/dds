import { type CareRecord, type RecordType, type Supply } from "../domain/model";

export type Page = "Today" | "Records" | "Analysis" | "My" | "Supplies" | "Record types" | "Settings" | "Appearance" | "Interaction" | "Backup" | "Storage" | "Cloud";
export type Modal =
  | {
      kind: "record";
      type: RecordType;
      record: CareRecord | null;
      child: string;
    }
  | { kind: "type" | "supply" | "child" }
  | { kind: "restock"; supply: Supply }
  | null;
