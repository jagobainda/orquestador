import { isApiError } from "../../api/client";
import type { ProviderQuota } from "../../api/types";
import { errorText } from "../../app/ui";

const REVISION_CONFLICT =
  "La configuración ha cambiado en otro lugar. Se ha recargado la lista; revisa el estado y vuelve a intentarlo.";

export function quotaText(quota: ProviderQuota): string {
  const remaining =
    quota.remainingPct === null
      ? "sin observación"
      : `${quota.remainingPct.toLocaleString("es-ES", { maximumFractionDigits: 1 })} % restante`;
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

export function toggleFailure(error: unknown): {
  reload: boolean;
  message: string;
} {
  return isApiError(error, "revision_conflict") ||
    isApiError(error, "revision_required")
    ? { reload: true, message: REVISION_CONFLICT }
    : { reload: false, message: errorText(error) };
}
