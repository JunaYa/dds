import { createContext, useContext } from "react";

/** Opens the shared capture panel; null where the platform has no such panel. */
export const RecordCaptureContext = createContext<(() => void) | null>(null);

export function useRecordCapture() {
  return useContext(RecordCaptureContext);
}
