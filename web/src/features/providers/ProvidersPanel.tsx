import { useId, useState } from "react";

import { api } from "../../api/client";
import type { Provider, ProviderQuota } from "../../api/types";
import { useApp } from "../../app/AppContext";
import { useActiveRun } from "../../app/useActiveRun";
import {
  alertClass,
  buttonClass,
  cardClass,
  focusRing,
  rowClass,
  useFailure,
} from "../chat/ui";
import { ProviderMarker } from "./ProviderMarker";
import {
  observationText,
  quotaText,
  TOGGLE_SCOPE,
  toggleFailure,
} from "./providers";

export function ProvidersPanel() {
  const { providers: list, reloadProviders, notifyError } = useApp();
  const { activeRun } = useActiveRun();
  const [saving, setSaving] = useState(false);
  const { message, setMessage, fail } = useFailure();

  const load = () => {
    reloadProviders().catch(fail);
  };

  const toggle = (provider: Provider, etag: string) => {
    setSaving(true);
    setMessage(null);
    api
      .setProviderEnabled(provider.id, etag, !provider.enabled)
      .then(reloadProviders)
      .catch((error: unknown) => {
        notifyError(error);
        const failure = toggleFailure(error);
        setMessage(failure.message);
        if (failure.reload) {
          load();
        }
      })
      .finally(() => setSaving(false));
  };

  return (
    <section aria-labelledby="providers-title" className={cardClass}>
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h2 id="providers-title" className="text-lg font-semibold">
          Proveedores
        </h2>
        <button
          type="button"
          className={buttonClass}
          disabled={saving}
          onClick={load}
        >
          Actualizar
        </button>
      </div>
      {activeRun !== null && (
        <p role="status" className={`mt-4 ${alertClass}`}>
          {TOGGLE_SCOPE}
        </p>
      )}
      {message !== null && (
        <p role="alert" className={`mt-4 ${alertClass}`}>
          {message}
        </p>
      )}
      {list === null ? (
        <p className="mt-4 text-muted">Cargando proveedores…</p>
      ) : list.providers.length === 0 ? (
        <p className="mt-4 text-muted">No hay proveedores configurados.</p>
      ) : (
        <ul className="mt-4 flex flex-col gap-4">
          {list.providers.map((provider) => (
            <ProviderItem
              key={provider.id}
              provider={provider}
              disabled={saving}
              onToggle={() => toggle(provider, list.etag)}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

export function ProviderItem({
  provider,
  disabled,
  onToggle,
}: {
  provider: Provider;
  disabled: boolean;
  onToggle(): void;
}) {
  const nameId = useId();
  const reasonId = useId();
  const locked = !provider.enabled && !provider.canEnable;
  return (
    <li className={`flex flex-col gap-3 p-4 ${rowClass}`}>
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex flex-wrap items-center gap-3">
          <ProviderMarker color={provider.color} />
          <span id={nameId} className="font-semibold">
            {provider.name}
          </span>
          <span className="text-sm text-muted">
            Verificación: {provider.verification}
          </span>
        </div>
        <div className="flex items-center gap-3">
          <button
            type="button"
            role="switch"
            aria-checked={provider.enabled}
            aria-labelledby={nameId}
            aria-describedby={
              provider.disabledReason === null ? undefined : reasonId
            }
            disabled={disabled || locked}
            onClick={onToggle}
            className={`inline-flex h-8 w-15 shrink-0 items-center rounded-full border border-muted bg-surface px-1 inset-shadow-sunken disabled:cursor-not-allowed ${focusRing}`}
          >
            <span
              aria-hidden="true"
              className={`size-6 rounded-full shadow-control transition-transform duration-180 ease-control motion-reduce:transition-none ${
                provider.enabled ? "translate-x-6 bg-accent-strong" : "bg-muted"
              }`}
            />
          </button>
          <span
            className={provider.enabled ? alertClass : "font-medium text-muted"}
          >
            {provider.enabled ? "Activado" : "Desactivado"}
          </span>
        </div>
      </div>
      {provider.disabledReason !== null && (
        <p id={reasonId} className="text-sm text-muted">
          {provider.disabledReason}
        </p>
      )}
      <QuotaList quotas={provider.quotas} />
    </li>
  );
}

function QuotaList({ quotas }: { quotas: ProviderQuota[] }) {
  if (quotas.length === 0) {
    return <p className="text-sm text-muted">Sin presupuestos de cuota.</p>;
  }
  return (
    <ul aria-label="Cuotas" className="flex flex-col gap-1 text-sm">
      {quotas.map((quota) => {
        const observation = observationText(quota);
        return (
          <li key={quota.budgetId}>
            <span className={quota.blocked ? alertClass : ""}>
              {quotaText(quota)}
            </span>
            {observation !== null && (
              <span className="text-muted"> · {observation}</span>
            )}
          </li>
        );
      })}
    </ul>
  );
}
