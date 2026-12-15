# Reviewer model identity

A model served through a different provider can have the same capabilities and blind spots as the author's model. Review selection needs to recognize both routes as the same model.

Compare model references by their ID after the first slash or by their configured family and version when both fields are non-empty. Matching IDs also identify the same model when a reference is absent from configuration. Review selection excludes a match as a hard eligibility rule and continues to prefer another provider among equivalent eligible reviewers.

Explicit `--excluir` entries still match the exact reference, so an orchestrator can exclude one launch route. The author-model filter applies only to review.
