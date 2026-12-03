import { useId, useReducer, useState, type ChangeEvent } from "react";

import { api, isApiError } from "../../api/client";
import { useApp } from "../../app/AppContext";
import {
  alertClass,
  buttonClass,
  cardClass,
  noticeClass,
  useFailure,
} from "../chat/ui";
import {
  exportFileName,
  importReducer,
  initialImport,
  type ImportFlow,
} from "./importFlow";

function saveFile(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  URL.revokeObjectURL(url);
}

export function DataPanel() {
  const { activeRuns, refreshActiveRuns, notifyError, dataChanged } = useApp();
  const runsActive = activeRuns.length > 0;
  const [flow, dispatch] = useReducer(importReducer, initialImport);
  const [exporting, setExporting] = useState(false);
  const exportFailure = useFailure();
  const fileId = useId();
  const busy = flow.step === "previewing" || flow.step === "committing";

  const download = () => {
    setExporting(true);
    exportFailure.setMessage(null);
    api
      .exportData()
      .then((archive) => saveFile(archive, exportFileName(new Date())))
      .catch(exportFailure.fail)
      .finally(() => setExporting(false));
  };

  const failed = (error: unknown) => {
    notifyError(error);
    dispatch({ type: "failed", error });
    if (isApiError(error, "host_busy")) {
      refreshActiveRuns();
    }
  };

  const choose = (event: ChangeEvent<HTMLInputElement>) => {
    const archive = event.target.files?.[0];
    event.target.value = "";
    if (archive === undefined) {
      return;
    }
    dispatch({ type: "selected", fileName: archive.name });
    api
      .previewImport(archive)
      .then((preview) => dispatch({ type: "previewed", preview }))
      .catch(failed);
  };

  const commit = (importId: string) => {
    dispatch({ type: "confirmed" });
    api
      .commitImport(importId)
      .then(() => {
        dispatch({ type: "committed" });
        dataChanged();
      })
      .catch(failed);
  };

  return (
    <section aria-labelledby="data-title" className={cardClass}>
      <h2 id="data-title" className="text-lg font-semibold">
        Datos
      </h2>
      <h3 className="mt-4 font-semibold">Exportar</h3>
      <p className="mt-2 text-muted">
        Descarga un ZIP con la configuración de proveedores, la política y el
        histórico. No incluye transcripciones, credenciales ni registros.
      </p>
      <div className="mt-3">
        <button
          type="button"
          className={buttonClass}
          disabled={exporting}
          onClick={download}
        >
          {exporting ? "Exportando…" : "Exportar datos"}
        </button>
      </div>
      {exportFailure.message !== null && (
        <p role="alert" className={`mt-3 ${alertClass}`}>
          {exportFailure.message}
        </p>
      )}
      <h3 className="mt-6 font-semibold">Importar</h3>
      <p className="mt-2 text-muted">
        Sustituye la configuración y el histórico por los de un ZIP exportado.
        Primero se revisa el archivo y, al confirmar, se guarda una copia de
        seguridad de los datos actuales.
      </p>
      {runsActive && (
        <p role="status" className={`mt-3 ${alertClass}`}>
          Hay ejecuciones activas: puedes revisar un archivo, pero no importarlo
          hasta que terminen.
        </p>
      )}
      <div className="mt-3 flex flex-col gap-2">
        <label htmlFor={fileId} className="font-semibold">
          Archivo ZIP
        </label>
        <input
          id={fileId}
          type="file"
          accept=".zip,application/zip"
          disabled={busy}
          onChange={choose}
          className="peer sr-only"
        />
        <label
          htmlFor={fileId}
          className={`${buttonClass} w-fit cursor-pointer peer-focus-visible:outline-2 peer-focus-visible:outline-offset-4 peer-focus-visible:outline-accent-strong peer-disabled:cursor-not-allowed peer-disabled:text-muted peer-disabled:shadow-none`}
        >
          Elegir archivo ZIP…
        </label>
      </div>
      <ImportStatus
        flow={flow}
        blocked={runsActive}
        onConfirm={commit}
        onCancel={() => dispatch({ type: "canceled" })}
      />
    </section>
  );
}

export function ImportStatus({
  flow,
  blocked,
  onConfirm,
  onCancel,
}: {
  flow: ImportFlow;
  blocked: boolean;
  onConfirm(importId: string): void;
  onCancel(): void;
}) {
  switch (flow.step) {
    case "idle":
      return flow.error === null ? null : (
        <p role="alert" className={`mt-4 ${alertClass}`}>
          {flow.error}
        </p>
      );
    case "previewing":
      return (
        <p role="status" className="mt-4 text-muted">
          Revisando «{flow.fileName}»…
        </p>
      );
    case "done":
      return (
        <p role="status" className={`mt-4 ${alertClass}`}>
          Datos importados. Los anteriores se han guardado en una copia de
          seguridad.
        </p>
      );
    default: {
      const { preview } = flow;
      const committing = flow.step === "committing";
      return (
        <div className={`mt-4 ${noticeClass}`}>
          <h4 className="font-semibold">Vista previa de «{flow.fileName}»</h4>
          <ul className="list-disc pl-5">
            <li>
              {preview.willReplace
                ? "Sustituirá la configuración y el histórico actuales."
                : "No hay datos actuales que sustituir."}
            </li>
            <li>Esquema del histórico: versión {preview.sqliteUserVersion}.</li>
            <li>La vista previa caduca a los 10 minutos.</li>
          </ul>
          {flow.error !== null && (
            <p role="alert" className={alertClass}>
              {flow.error}
            </p>
          )}
          <div className="flex flex-wrap gap-4">
            <button
              type="button"
              className={buttonClass}
              disabled={blocked || committing}
              onClick={() => onConfirm(preview.importId)}
            >
              {committing ? "Importando…" : "Confirmar importación"}
            </button>
            <button
              type="button"
              className={buttonClass}
              disabled={committing}
              onClick={onCancel}
            >
              Cancelar
            </button>
          </div>
        </div>
      );
    }
  }
}
