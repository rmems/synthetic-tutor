# evals/

Held-out evaluation material, frozen objective definitions, the versioned rubric, and release evidence for the two evaluation tracks.

## Layout

- `heldout/` — frozen held-out inputs that must never appear in training splits. `crates/tutor-build` decontaminates against them ([#8](https://github.com/rmems/synthetic-tutor/issues/8)).
- `rubric.md` — versioned scoring rubric (`tutoring-rubric-v1` for SFT, `cpt-rubric-v1` for CPT).
- `definitions/sft-v1.json` — frozen SFT definition: task IDs, source SHA-256, scorer version, decoding, thresholds, named baseline.
- `definitions/cpt-v1.json` — frozen CPT definition; inputs are `pending_inputs` until verified CPT documents exist. Missing CPT data cannot invalidate the SFT result.
- `status.md` — named baseline and outstanding release evidence.

## Commands (`crates/tutor-eval`)

```sh
# 1. Verify frozen definitions, source hashes, and cross-objective leakage rejection
cargo run -p tutor-eval --bin tutor-eval -- freeze-check \
  --definitions evals/definitions --root .

# 2. Sample a human QA queue for one family and objective (pilot minimum: 30)
cargo run -p tutor-eval --bin tutor-eval -- qa init \
  --definition evals/definitions/sft-v1.json \
  --family derivatives-pilot --rows datasets/derivatives-pilot/train.jsonl \
  --sample 30 --out qa/derivatives-pilot-sft.json

# 3. Record each independent review verdict (all rubric criteria required)
cargo run -p tutor-eval --bin tutor-eval -- qa record \
  --queue qa/derivatives-pilot-sft.json --item <row_id> \
  --reviewer <reviewer-or-independent-run> --result pass \
  --check diagnosis_correct=true --check no_answer_dumping=true \
  --check graded_targeted_hint=true --check correct_final_confirmation=true \
  --check appropriate_followup=true

# 4. Stage a per-objective Hugging Face export bundle from a tutor-build output
cargo run -p tutor-eval --bin tutor-eval -- bundle \
  --source datasets/derivatives-pilot --family derivatives-pilot \
  --objective sft --version v1 --card card-metadata.json \
  --out datasets/hf/derivatives-pilot-sft-v1

# 5. Independently validate the bundle with its own QA and measured eval report
cargo run -p tutor-eval --bin tutor-eval -- validate \
  --bundle datasets/hf/derivatives-pilot-sft-v1 \
  --qa qa/derivatives-pilot-sft.json --eval-report evals/results/sft-v1.json \
  --definition evals/definitions/sft-v1.json --require-ready --out report-sft.json

# 6. Check publishing-account access before upload (never uploads by itself)
cargo run -p tutor-eval --bin tutor-eval -- publish \
  --bundle datasets/hf/derivatives-pilot-sft-v1 \
  --qa qa/derivatives-pilot-sft.json --eval-report evals/results/sft-v1.json \
  --definition evals/definitions/sft-v1.json \
  --hf-repo rmems/derivatives-pilot-sft --out publication-sft.json
```

The bundle contains split JSONL files, the assembly manifest and its digest, a generated `CARD.md` (coverage, provenance, permitted uses, verification, limits, split counts, SHA-256 hashes), `release.json`, and `checksums.sha256`. Bundles are immutable: an existing output directory is refused. `validate` rejects QA approval or measured evaluation evidence scoped to the other objective, another family, or another frozen definition.

`publish` is a preflight: it validates the bundle, checks `HF_TOKEN` with a `whoami` request, and records a concrete blocker (`hf_credentials_missing`, `hf_account_access_failed`, or release evidence gaps) instead of uploading. Actual upload and the Notion HF Registry entry are explicit follow-up steps (see `docs/evaluation-and-publication.md` and `evals/status.md`).
