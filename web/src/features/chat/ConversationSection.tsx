import { useCallback, useEffect, useState } from "react";

import { api } from "../../api/client";
import { useApp } from "../../app/AppContext";
import { RunView } from "./RunView";
import { StartPanel, type ModelChoice } from "./StartPanel";
import { errorText } from "./ui";

export function withProjects(
  mounted: string[],
  projectIds: (string | null)[],
): string[] {
  const fresh = new Set(
    projectIds.filter(
      (id): id is string => id !== null && !mounted.includes(id),
    ),
  );
  return fresh.size === 0 ? mounted : [...mounted, ...fresh];
}

export function ConversationSection({ visible }: { visible: boolean }) {
  const { state, providers, notifyError, closeRun } = useApp();
  const [models, setModels] = useState<ModelChoice>({
    list: null,
    error: null,
  });
  const [mounted, setMounted] = useState<string[]>([]);
  const activeId = state.activeProject?.id ?? null;
  const projectIds = withProjects(mounted, [
    activeId,
    ...Object.keys(state.runs),
  ]);
  if (projectIds !== mounted) {
    setMounted(projectIds);
  }

  const loadModels = useCallback(() => {
    api
      .orchestratorModels()
      .then((list) => setModels({ list, error: null }))
      .catch((error: unknown) => {
        notifyError(error);
        setModels({ list: null, error: errorText(error) });
      });
  }, [notifyError]);

  useEffect(() => {
    loadModels();
  }, [providers, loadModels]);

  return (
    <>
      {activeId === null && (
        <StartPanel
          projectId={null}
          models={models}
          reloadModels={loadModels}
        />
      )}
      {projectIds.map((projectId) => {
        const entry = state.runs[projectId];
        return (
          <div
            key={projectId}
            hidden={projectId !== activeId}
            className="flex min-h-0 flex-1 flex-col"
          >
            {entry === undefined ? (
              <StartPanel
                projectId={projectId}
                models={models}
                reloadModels={loadModels}
              />
            ) : (
              <RunView
                key={entry.runId}
                entry={entry}
                visible={visible && projectId === activeId}
                onNew={() => closeRun(projectId)}
              />
            )}
          </div>
        );
      })}
    </>
  );
}
