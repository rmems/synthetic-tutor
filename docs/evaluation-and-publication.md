# Evaluation and publication workflow

Issue [#21](https://github.com/rmems/synthetic-tutor/issues/21) requires separate evaluation, QA, and release artifacts for CPT and SFT. The `tutor-eval` crate implements the offline, deterministic parts; live model inference and Hugging Face upload remain external steps that leave recorded evidence.

## 1. Frozen definitions and rubric

- `evals/rubric.md` carries the versioned SFT and CPT rubrics.
- `evals/definitions/sft-v1.json` and `evals/definitions/cpt-v1.json` freeze objective, task IDs, held-out source SHA-256 values, scorer version, decoding, thresholds, and the named baseline.
- `tutor-eval freeze-check` re-hashes each frozen source, verifies the task IDs/topics in the source file match the definition, and rejects cross-objective leakage: a task ID or held-out source cannot belong to both objectives.
- A ready definition has at least one frozen source; a pending definition has none and carries a reason. CPT stays `pending_inputs` until verified CPT documents exist, without blocking the SFT track.

## 2. Human QA queue

`tutor-eval qa init` samples rows deterministically from export JSONL for one family and objective using a frozen definition. The pilot requirement is at least 30 full-item verdicts. `tutor-eval qa record` requires every criterion for the queue's objective and rejects duplicate verdicts, missing criteria, and inconsistent pass/fail records. `qa summary` reports counts, pass rate, defect rates by reason, and criterion failure rates with explicit denominators.

## 3. Per-objective export bundle

`tutor-eval bundle` takes one `tutor-build` output directory and stages an immutable Hugging Face-ready bundle for exactly one objective:

- split JSONL files (`train.jsonl`, `validation.jsonl`, `test.jsonl`);
- the assembly `manifest.json` and its SHA-256 sidecar;
- `CARD.md` with coverage, provenance, permitted uses, verification, limits, split counts, and SHA-256 hashes;
- `release.json` with family, objective, version, split counts, and file digests;
- `checksums.sha256` covering every bundle file.

Existing output directories are refused; changing content requires a new version.

## 4. Independent export validation and reports

`tutor-eval validate` verifies the bundle's manifests, checksums, split counts, card sections, and row IDs, then checks that QA and evaluation evidence carry the same objective, family, definition version, and scorer version. The other objective's QA approval or measured result is rejected with a scope-mismatch error; a release can never inherit it. The report records integrity, objective-scoped QA rates, objective-scoped eval status, readiness, and outstanding evidence.

## 5. Publication preflight and registry

`tutor-eval publish` validates release readiness, checks `HF_TOKEN` against the Hugging Face `whoami` API, and writes a `PublicationReport`. It never uploads. If credentials are missing, the API rejects the token, or release evidence is incomplete, the report records a concrete blocker (`hf_credentials_missing`, `hf_account_access_failed`, or the validation outstanding items) and exits 2.

After a real upload, record the artifact in the Notion HF Registry with: Hugging Face repo and revision, release version, family, objective, card SHA-256, checksums SHA-256, QA queue digest, evaluation report digest, publishing account, and upload date. Version milestones still require a published GitHub Release with tag, run manifests, card, and checksums.
