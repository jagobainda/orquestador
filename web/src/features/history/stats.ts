import type { Stat, StatsFilter } from "../../api/types";
import { formatDuration } from "../viewer/workers";

export type FilterKey = keyof StatsFilter;

export type FilterOptions = Record<FilterKey, string[]>;

export const FILTERS: Record<FilterKey, { label: string; all: string }> = {
  provider: { label: "Proveedor", all: "Todos los proveedores" },
  model: { label: "Modelo", all: "Todos los modelos" },
  category: { label: "Categoría", all: "Todas las categorías" },
};

export const STAT_COLUMNS = [
  "Proveedor",
  "Modelo",
  "Versión",
  "Categoría",
  "Tareas",
  "n_eff",
  "Media",
  "LCB",
  "Fiabilidad",
  "Complejidad media",
  "Contradicciones",
  "Fallos operativos",
  "Duración mediana",
];

export const STATS_NOTE =
  "Media y LCB: puntuación de 0 a 1 y su cota inferior al 95 %. Si n_eff no llega al mínimo de muestras, la evidencia es insuficiente.";

const MISSING = "—";

export function formatNumber(value: number, digits = 3): string {
  return value.toLocaleString("es-ES", { maximumFractionDigits: digits });
}

function optional(value: number | null, format: (value: number) => string) {
  return value === null ? MISSING : format(value);
}

export function statKey(stat: Stat): string {
  return JSON.stringify([
    stat.provider,
    stat.model,
    stat.version,
    stat.category,
  ]);
}

export function statCells(stat: Stat): string[] {
  return [
    stat.provider,
    stat.model,
    stat.version ?? MISSING,
    stat.category,
    String(stat.tasks),
    formatNumber(stat.nEff, 2),
    formatNumber(stat.mean),
    formatNumber(stat.lcb),
    optional(stat.reliability, formatNumber),
    optional(stat.averageComplexity, (value) => formatNumber(value, 2)),
    String(stat.contradictions),
    String(stat.operationalFailures),
    optional(stat.medianDurationS, (seconds) => formatDuration(seconds * 1000)),
  ];
}

const distinct = (values: string[]) =>
  [...new Set(values)].sort((left, right) => left.localeCompare(right, "es"));

export function filterOptions(rows: Stat[]): FilterOptions {
  return {
    provider: distinct(rows.map((row) => row.provider)),
    model: distinct(rows.map((row) => row.model)),
    category: distinct(rows.map((row) => row.category)),
  };
}

export function withFilter(
  filter: StatsFilter,
  key: FilterKey,
  value: string,
): StatsFilter {
  const next = { ...filter };
  if (value === "") {
    delete next[key];
  } else {
    next[key] = value;
  }
  return next;
}

export function isUnfiltered(filter: StatsFilter): boolean {
  return Object.values(filter).every((value) => value === undefined);
}
