import type { SocketStatus } from "../api/runSocket";
import { cardClass, focusRing } from "../features/chat/ui";
import { ProjectsPanel } from "../features/projects/ProjectsPanel";
import { SECTION_LABELS, SECTIONS, type Section } from "./navigation";

const CONNECTION_LABELS: Record<SocketStatus, string> = {
  connecting: "Conectando…",
  open: "Conectado",
  reconnecting: "Reconectando…",
  closed: "Sin conexión en vivo",
};

const linkClass = `block rounded-control px-4 py-2 transition-shadow duration-180 ease-control contrast-more:border contrast-more:border-muted motion-reduce:transition-none ${focusRing}`;

export function Sidebar({
  section,
  connection,
}: {
  section: Section;
  connection: SocketStatus;
}) {
  return (
    <aside
      className={`my-8 ml-8 flex w-80 shrink-0 flex-col gap-8 overflow-y-auto ${cardClass}`}
    >
      <header className="flex flex-col gap-1">
        <h1 className="text-2xl font-semibold">Orquestador Desktop</h1>
        <p
          role="status"
          data-testid="socket-state"
          className="text-sm text-accent-strong"
        >
          {CONNECTION_LABELS[connection]}
        </p>
      </header>
      <nav aria-label="Secciones">
        <ul className="flex flex-col gap-2">
          {SECTIONS.map((id) => {
            const current = id === section;
            return (
              <li key={id}>
                <a
                  href={`#${id}`}
                  aria-current={current ? "page" : undefined}
                  className={`${linkClass} ${current ? "font-semibold inset-shadow-control ring-2 ring-accent-strong" : "hover:shadow-control"}`}
                >
                  {SECTION_LABELS[id]}
                </a>
              </li>
            );
          })}
        </ul>
      </nav>
      <ProjectsPanel />
    </aside>
  );
}
