import { useSyncExternalStore } from "react";

export const SECTION_LABELS = {
  conversacion: "Conversación",
  proveedores: "Proveedores",
  historico: "Histórico",
  datos: "Datos",
} as const;

export type Section = keyof typeof SECTION_LABELS;

export const SECTIONS = Object.keys(SECTION_LABELS) as Section[];

export function sectionFromHash(hash: string): Section {
  return SECTIONS.find((section) => `#${section}` === hash) ?? "conversacion";
}

function subscribe(onChange: () => void): () => void {
  addEventListener("hashchange", onChange);
  return () => removeEventListener("hashchange", onChange);
}

export function useSection(): Section {
  return useSyncExternalStore(subscribe, () => sectionFromHash(location.hash));
}
