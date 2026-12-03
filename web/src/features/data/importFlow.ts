import { isApiError } from "../../api/client";
import type { ErrorCode, ImportPreview } from "../../api/types";
import { errorText } from "../chat/ui";

export type ImportFlow =
  | { step: "idle"; error: string | null }
  | { step: "previewing"; fileName: string }
  | {
      step: "ready" | "committing";
      fileName: string;
      preview: ImportPreview;
      error: string | null;
    }
  | { step: "done" };

export type ImportAction =
  | { type: "selected"; fileName: string }
  | { type: "previewed"; preview: ImportPreview }
  | { type: "confirmed" }
  | { type: "committed" }
  | { type: "canceled" }
  | { type: "failed"; error: unknown };

export const initialImport: ImportFlow = { step: "idle", error: null };

const IMPORT_ERRORS: Partial<Record<ErrorCode, string>> = {
  import_stale:
    "La vista previa ha caducado o los datos han cambiado desde entonces. Elige de nuevo el archivo.",
  host_busy:
    "Hay ejecuciones activas. Espera a que terminen o detenlas antes de importar.",
  body_too_large: "El archivo supera el tamaño máximo de 100 MiB.",
};

export function importErrorText(error: unknown): string {
  if (!isApiError(error)) {
    return errorText(error);
  }
  if (error.code === "invalid_data") {
    return `No se puede importar el archivo. ${error.message}`;
  }
  return IMPORT_ERRORS[error.code] ?? error.message;
}

export function importReducer(
  flow: ImportFlow,
  action: ImportAction,
): ImportFlow {
  switch (action.type) {
    case "selected":
      return { step: "previewing", fileName: action.fileName };
    case "previewed":
      return flow.step === "previewing"
        ? {
            step: "ready",
            fileName: flow.fileName,
            preview: action.preview,
            error: null,
          }
        : flow;
    case "confirmed":
      return flow.step === "ready"
        ? { ...flow, step: "committing", error: null }
        : flow;
    case "committed":
      return flow.step === "committing" ? { step: "done" } : flow;
    case "canceled":
      return flow.step === "ready" ? initialImport : flow;
    case "failed": {
      const error = importErrorText(action.error);
      return flow.step === "committing" && isApiError(action.error, "host_busy")
        ? { ...flow, step: "ready", error }
        : { step: "idle", error };
    }
  }
}

export function exportFileName(now: Date): string {
  return `orquestador-datos-${now.toISOString().slice(0, 10)}.zip`;
}
