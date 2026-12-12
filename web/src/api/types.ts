export type Timestamp = string;

export type ErrorCode =
  | "invalid_request"
  | "authentication_required"
  | "forbidden_origin"
  | "not_found"
  | "revision_conflict"
  | "body_too_large"
  | "invalid_host"
  | "invalid_data"
  | "provider_unverified"
  | "revision_required"
  | "internal_error";

export interface ErrorBody {
  error: { code: ErrorCode; message: string };
}

export interface ProviderQuota {
  budgetId: string;
  remainingPct: number | null;
  blocked: boolean;
  observedAt: Timestamp | null;
  source: string | null;
}

export interface Provider {
  id: string;
  name: string;
  color: string;
  icon: string;
  enabled: boolean;
  verification: string;
  canEnable: boolean;
  disabledReason: string | null;
  quotas: ProviderQuota[];
}
