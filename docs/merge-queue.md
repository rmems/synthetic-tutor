# Merge queue

The proposed queue holds every pull request at entry and merge. Its
`number=0` condition cannot match a real pull request. Keep this hold until
a trusted publisher and a PR-specific review gate have been verified in
Mergify. A success under the existing `synthetic-tutor/reviewed-head` context
is insufficient. GitHub stores that status on a commit, so another PR can
inherit it and a same-commit rerun can leave it green.

Before activation, verify that GitHub branch rules route updates to `main`
through the queue and provision the `mergify-ready` label. Branch rule changes
need separate owner authorization. Keep Test Engine in collection-only mode.

## Review evidence required before activation

1. Bind evidence to this repository, PR number, head SHA and current `main`
   SHA. Wait for any stack predecessors to land. Verify the four GitHub
   Actions jobs and both CodeFactor conditions in
   [the queue configuration](../.mergify.yml).
2. Record the publisher, latest run or report ID, and outcome for every
   required reviewer on that PR and head, including Codex security review,
   Blocks, Kilo and CodeScene. For reviewers without a reliable check, verify
   the original provider report. A missing, pending, skipped, neutral, failed,
   stale or quota-blocked required review holds qualification. An optional
   skip requires a documented decision that the review is optional for this PR.
3. Check the reports from all required reviewers, including those whose check
   passed. Link every blocking finding and the evidence that it was cleared.
   Hold while any blocking finding, review request, changes request or
   unresolved review thread remains.
4. Verify that the gate checks these facts for the current PR before both
   queue entry and merge. A new head, base change, rerun, skipped review or
   reopened finding must invalidate the previous result. Keep the hold if any
   required provider can change without a reliable invalidation signal.

Once the owner separately approves activation and the automated gate is
verified, `rmems` must still apply `mergify-ready` and manually request
queueing. The queue is configured to check a current head in place. Hold and
investigate if Mergify creates a temporary batch commit.

## Offline hold fixtures

Evaluate the same conditions at queue entry and merge. These cases require
no published statuses, hosted simulation or queue requests.

| Fixture | Expected result |
| --- | --- |
| All existing predicates pass on a real PR, including the legacy status | Hold until the PR-specific gate is verified |
| A second PR shares that commit and its green status | Hold for missing evidence on the second PR |
| Required review restarts on the same head while the old status stays green | Hold for the new run |
| Latest required review is skipped, neutral, stale or otherwise non-successful | Hold for missing current success |
| Blocks or Kilo succeeds while its report contains an open blocking finding | Hold for the finding |
| CI or either CodeFactor condition fails, the PR is a draft, or a review thread is open | Hold independently of the activation condition |

On PR #78, [CodeRabbit skipped](https://github.com/rmems/synthetic-tutor/runs/163556140562),
[cubic reached its quota](https://github.com/rmems/synthetic-tutor/runs/163556029019)
and [Vortex did not review](https://github.com/rmems/synthetic-tutor/runs/163555661874).
[Blocks reported success with a finding](https://github.com/rmems/synthetic-tutor/runs/163553020322).
[Kilo's successful check](https://github.com/rmems/synthetic-tutor/runs/163552931284)
also had a [report recommending changes](https://github.com/rmems/synthetic-tutor/pull/78#issuecomment-8233938756).

## CodeFactor

Verify dashboard analysis for `main` and pull requests before activation.
Keep security, complexity and duplication analysis enabled. This repository
adds no suppressions or file exclusions. If an exclusion becomes necessary,
use CodeFactor's documented [file settings](https://docs.codefactor.io/common-tasks/ignoring-files/)
for generated, vendor or build paths only. Use the documented
[analysis tools](https://docs.codefactor.io/bootcamp/analysis-tools/) for
any tool-specific settings.
