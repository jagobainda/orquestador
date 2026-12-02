import { isApiError } from "../../api/client";
import type { Provider, ProviderQuota } from "../../api/types";
import { errorText } from "../chat/ui";
import { formatNumber } from "../history/stats";

export const TOGGLE_SCOPE =
  "Hay una ejecución activa: el cambio solo afecta a las próximas selecciones. El orquestador y los trabajadores en curso siguen igual.";

const REVISION_CONFLICT =
  "La configuración ha cambiado en otro lugar. Se ha recargado la lista; revisa el estado y vuelve a intentarlo.";

export function quotaText(quota: ProviderQuota): string {
  const remaining =
    quota.remainingPct === null
      ? "sin observación"
      : `${formatNumber(quota.remainingPct, 1)} % restante`;
  return quota.blocked
    ? `${quota.budgetId}: bloqueada, ${remaining}`
    : `${quota.budgetId}: ${remaining}`;
}

export function observationText(
  quota: ProviderQuota,
  timeZone?: string,
): string | null {
  if (quota.observedAt === null) {
    return null;
  }
  const date = new Date(quota.observedAt).toLocaleString("es-ES", {
    dateStyle: "short",
    timeStyle: "short",
    timeZone,
  });
  return quota.source === null
    ? `observada el ${date}`
    : `observada el ${date} (${quota.source})`;
}

export function replaceProvider(
  providers: Provider[],
  provider: Provider,
): Provider[] {
  return providers.map((known) =>
    known.id === provider.id ? provider : known,
  );
}

export function toggleFailure(error: unknown): {
  reload: boolean;
  message: string;
} {
  return isApiError(error, "revision_conflict") ||
    isApiError(error, "revision_required")
    ? { reload: true, message: REVISION_CONFLICT }
    : { reload: false, message: errorText(error) };
}
