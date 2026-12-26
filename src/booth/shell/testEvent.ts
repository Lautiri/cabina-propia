import { emptyForm, formToInput, type EventRecord } from "../../lib/booth/events";

/** An event record as the backend returns it, for tests. */
export function makeEvent(patch: Partial<EventRecord> = {}): EventRecord {
  return {
    ...formToInput({ ...emptyForm("10X15-1"), name: "Fiesta" }),
    id: 1,
    status: "draft",
    designRemoteId: null,
    designOverlayPath: null,
    driveFolderId: null,
    driveFolderUrl: null,
    theme: null,
    hasData: false,
    createdAt: "2026-01-01 00:00:00",
    updatedAt: "2026-01-01 00:00:00",
    ...patch,
  };
}
