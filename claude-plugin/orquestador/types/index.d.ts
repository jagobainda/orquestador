export type WorkerLabels = Record<string, string>;

declare module "claude-code" {
  interface PluginState {
    orquestador: { labels: Shaped<WorkerLabels> };
  }
}
