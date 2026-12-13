# Worker display model and native close

## Context

Provider workers displayed Haiku in the Agent map regardless of the model they ran on. Native Claude workers required the orchestrator to close their assignments by hand.

## Decision

- The `agent.spawn` hook reads the provider model's Claude equivalent from `orq modelo equivalente` and sets the spawn model. This uses the engine's model field and keeps one agent type per provider. The row hook can edit the label, body and visibility.
- The `agent.report` hook uses the task ID in a native Claude subagent's description to call `orq registrar cierre` in the agent's working directory. It passes the status and elapsed time and delivers the report unchanged even if closing fails. See the [plugin contract](../contracts/claude-code-plugin.md#native-claude-subagents).

## Accepted risk

If turn interception fails after an Opus or Fable spawn, that turn runs on the chosen model with `tools: Read` and an instruction to stop without using tools. When the plugin does not load, the agent definition defaults to Haiku.
