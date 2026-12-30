# Merge queue

Hold queue requests until the configuration is on `main` and the required
conditions have been verified in Mergify. At activation, provision the
`mergify-ready` label and verify that GitHub branch rules route updates to
`main` through the queue. Branch rules need separate owner authorization.
Keep Test Engine in collection-only mode.

1. Record the PR head and current `main` SHAs. Bring the PR up to date and
   wait for any stack predecessors to land.
2. Verify that all four GitHub Actions jobs and the publisher-qualified checks
   in [the queue configuration](../.mergify.yml) passed on that head.
3. Record completion on that same head for required reviewers that lack an
   authoritative passing check. Include Codex security review and any
   required CodeRabbit, cubic or Vortex review. A pending, skipped or
   quota-blocked required review holds the queue. Confirm there are no
   outstanding review requests, changes requested or unresolved threads.
   Record how every blocking finding was cleared, including findings that
   appear only in a review report. Link the finding and its resolution. Hold
   qualification while any blocking finding remains open.
4. As `rmems`, post the `synthetic-tutor/reviewed-head` success status on the
   reviewed commit with a link to the evidence. Verify the current status
   author and both SHAs before applying `mergify-ready` and commenting
   `@mergifyio queue`. Mergify matches the status by context and separately
   restricts who can request queueing.

A push or base change invalidates qualification. A required review that is
reopened, rerun or otherwise ceases to qualify invalidates it even on the same
commit. Before initiating a rerun, or as soon as an external change is known,
post a pending status under `synthetic-tutor/reviewed-head` on the previously
qualified SHA, cancel any queue request and remove `mergify-ready`. Restore
success only after collecting fresh evidence. The queue also blocks pending
or failed review checks from CodeRabbit, cubic, Vortex and Amazon Q when they
publish a check. Keep the queue on hold if an external review can change
during queueing without a reliable signal or prior maintainer invalidation.

The queue is configured to check a current head in place. Hold the queue and
investigate if Mergify creates a temporary batch commit.

## CodeFactor

Verify dashboard analysis for `main` and pull requests before activation.
Keep security, complexity and duplication analysis enabled. This repository
adds no suppressions or file exclusions. If an exclusion becomes necessary,
use CodeFactor's documented [file settings](https://docs.codefactor.io/common-tasks/ignoring-files/)
for generated, vendor or build paths only. Use the documented
[analysis tools](https://docs.codefactor.io/bootcamp/analysis-tools/) for
any tool-specific settings.
