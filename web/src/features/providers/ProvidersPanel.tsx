import type { Provider } from "../../api/types";
import { ProviderMarker } from "./ProviderMarker";

export function ProvidersPanel({ providers }: { providers: Provider[] }) {
  return (
    <section className="rounded-card bg-surface p-6 shadow-raised">
      <h2 className="text-lg font-semibold">Proveedores</h2>
      <ul className="mt-4 flex flex-col gap-3">
        {providers.map((provider) => (
          <li
            key={provider.id}
            className="flex items-center gap-3 rounded-control px-4 py-2 shadow-control"
          >
            <ProviderMarker color={provider.color} />
            <span>{provider.name}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
