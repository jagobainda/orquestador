# Selection overrides and Claude model tiers

A provider budget in reserve can enter pressure when its limiting window resets within the configured interval and quota remains. Budgets shared with the orchestrator keep their reserve. Older policies without the interval keep the original behavior.

An orchestrator can force a model with a bounded reason. The selection applies the hard eligibility filters and records the choice, the stated reason and the automatic alternative in the existing selection fields. The result lists ignored limits.

Worker models declare `equivalente_claude` explicitly. The existing `gama` groups several high-end models together, so it cannot identify which Claude tier the plugin should display.
