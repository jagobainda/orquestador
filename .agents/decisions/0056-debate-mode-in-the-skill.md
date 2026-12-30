# Debate mode in the skill

## Context

Several real runs used the orchestrator to make models debate a design: blind proposals, anonymized critique and voting, consensus, specification and cross-validation. The user described the method by hand each time, and the runs repeated the same failures. A debater read the orchestrator's state file and saw who wrote each proposal, file names such as `R1-<model>` leaked authorship, one model exceeded the size limits after a warning, and a false note by the moderator had to be corrected by two debaters.

## Decision

- Debate mode lives in the Markdown skill: a short section in `SKILL.md`, the method in `referencias/debate.md` and the session texts in `plantillas/debate.md`. `orq` does not change. It already covers the deterministic parts: one task and assignment per debater and round, forced selection, authorizations, quotas, supervised launches and reviewer exclusion by model identity ([ADR 0048](0048-reviewer-model-identity.md)). An `orq debate` subcommand would add a schema and maintenance without a demonstrated need.
- A `Debate:` line activates the mode. `Modo:` already means `noche` or `normal`, and `orq` rejects any other value, so the two keys stay independent and can be combined.
- Isolation is stated as what is enforced and what is only checked. Only Antigravity in read-only mode blocks reads outside the granted directories. A probe with a Claude worker launched by `orq` in read-only mode read a file outside every directory it had received, and Codex receives no directory list in that mode. The private folder and the debate folder therefore live outside the session scratchpad that Claude Code announces to its subagents, no granted directory contains the private folder or another debater's folder, the brief forbids other reads, and the moderator checks the traces after each round. `orq` hands Kimi its brief as a file beside `meta.json`, so a Kimi debater gets a launch folder of its own, moved to the private folder when it ends.
- The mechanical worker that anonymizes proposals and drafts the document runs read-only and returns its files, and the moderator saves them after checking them. A writing role would run without a sandbox and could place unreviewed text in front of the debaters.
- The moderator writes the contract and the minutes, so its model counts as an author when the reviewer is selected.
- Debaters are letters in task IDs, paths, file names and descriptions. An ID holds only the round and the letter, because authorizations name exact task IDs and are fixed before the finalists are known. Each round is a new session that does not receive its own earlier reports, so two instances of one model stay separate and no debater is told which proposal it wrote.
- A debater's vote for its own proposal does not count. The private minutes show both tallies; debaters only see the outcome, because with few debaters the difference between the tallies reveals who wrote each proposal. A family of merged proposals takes the best score of each ballot instead of the sum, so submitting more proposals gives no advantage. The most voted option wins, and the moderator breaks a tie with the ordered criteria of the frozen contract and records the dissent.

## Consequences

The mode works with the `orq` already installed and with any provider mix, including several instances of one model. Read isolation depends on the brief and on trace checks for every provider except Antigravity, so a breach is detected after the round, and the round is repeated or annulled. The moderator counts votes and measures sizes by hand. If that proves error-prone in real runs, it is the first candidate for a deterministic command.
