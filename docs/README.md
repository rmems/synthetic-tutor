# docs/

[Offline teacher readiness for Hermes](teacher-readiness.md): a local mock command,
future non-secret provider configuration, and the still-blocked live/rights gates.

Project documents that the pipeline code and dataset cards cite: what we are building and for whom ([mission.md](mission.md)), how the tutor must behave ([tutor-policy.md](tutor-policy.md)), which teacher models and sources may be used ([rights.md](rights.md)), the misconception label set ([taxonomy.md](taxonomy.md)), and the batch cadence + run-log rules ([cadence.md](cadence.md), [#7](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/7)). [taxonomy.md](taxonomy.md) is populated ([#6](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/6)) and [tutor-policy.md](tutor-policy.md) states policy v1 ([#13](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/13)) — its system prompt is [`prompts/tutor-system-v1.txt`](../prompts/tutor-system-v1.txt) — and [rights.md](rights.md) carries the rights registry ([#17](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/17)). The rest are stubs owned by their follow-up issues; the issue fills it in, the code links to it.


[Evaluation and publication workflow](evaluation-and-publication.md) describes the frozen CPT/SFT definitions, versioned rubric, human QA queue, per-objective Hugging Face bundle validation, and publication preflight ([#21](https://github.com/rmems/synthetic-tutor/issues/21)).
