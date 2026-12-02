import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { Provider } from "../../api/types";
import { AppContext } from "../../app/AppContext";
import { appContextStub } from "../../app/appContextStub";
import { ProviderItem, ProvidersPanel } from "./ProvidersPanel";

const provider = (overrides: Partial<Provider> = {}): Provider => ({
  id: "example",
  name: "Example",
  color: "#336699",
  icon: "",
  enabled: true,
  verification: "verificado",
  canEnable: true,
  disabledReason: null,
  quotas: [
    {
      budgetId: "semana",
      remainingPct: 37.5,
      blocked: false,
      observedAt: "2026-12-02T18:00:00Z",
      source: "cli",
    },
    {
      budgetId: "sesion",
      remainingPct: null,
      blocked: true,
      observedAt: null,
      source: null,
    },
  ],
  ...overrides,
});

const item = (value: Provider, disabled = false) =>
  renderToStaticMarkup(
    <ul>
      <ProviderItem provider={value} disabled={disabled} onToggle={() => {}} />
    </ul>,
  );

const referencedText = (html: string, attribute: string) => {
  const id = new RegExp(`${attribute}="([^"]+)"`).exec(html)?.[1];
  return new RegExp(`id="${id}"[^>]*>([^<]*)<`).exec(html)?.[1];
};

describe("ProvidersPanel", () => {
  it("renders a loading state before the first response", () => {
    const html = renderToStaticMarkup(
      <AppContext value={appContextStub()}>
        <ProvidersPanel />
      </AppContext>,
    );
    expect(html).toContain("Proveedores");
    expect(html).toContain("Cargando proveedores…");
    expect(html).not.toContain("ejecución activa");
  });

  const panel = (providers: Provider[]) =>
    renderToStaticMarkup(
      <AppContext
        value={appContextStub({ providers: { providers, etag: "" } })}
      >
        <ProvidersPanel />
      </AppContext>,
    );

  it("renders the providers loaded in the app context", () => {
    expect(panel([provider()]).match(/role="switch"/g)).toHaveLength(1);
  });

  it("renders an explicit empty state", () => {
    expect(panel([])).toContain("No hay proveedores configurados.");
  });

  it("renders an enabled provider as a labelled switch with its quotas", () => {
    const html = item(provider());
    expect(html).toContain('role="switch"');
    expect(html).toContain('aria-checked="true"');
    expect(referencedText(html, "aria-labelledby")).toBe("Example");
    expect(html).toContain("Activado");
    expect(html).toContain("Verificación: verificado");
    expect(html).toContain("semana: 37,5 % restante");
    expect(html).toContain("(cli)");
    expect(html).toContain("sesion: bloqueada, sin observación");
    expect(html).toContain('data-testid="provider-marker"');
    expect(html).not.toMatch(/<button[^>]*disabled=""/);
  });

  it("locks the switch and explains why a provider cannot be enabled", () => {
    const html = item(
      provider({
        enabled: false,
        canEnable: false,
        verification: "pendiente",
        disabledReason: "Falta verificar el proveedor.",
        quotas: [],
      }),
    );
    expect(html).toContain('aria-checked="false"');
    expect(html).toContain("Desactivado");
    expect(html).toMatch(/<button[^>]*disabled=""/);
    expect(referencedText(html, "aria-describedby")).toBe(
      "Falta verificar el proveedor.",
    );
    expect(html).toContain("Sin presupuestos de cuota.");
  });

  it("disables every switch while a change is being saved", () => {
    expect(item(provider(), true)).toMatch(/<button[^>]*disabled=""/);
  });
});
