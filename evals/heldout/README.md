# Held-out evaluation

This directory contains frozen evaluation inputs for exact and near-duplicate
decontamination. Keep their prompts, references and IDs out of generation,
teacher packs, training and tuning.

[Derivative readiness v1](derivative-readiness-v1.jsonl) contains six hand-authored
prompts and references across the five planned derivative topics. Freeze the
UTF-8/LF bytes at SHA-256
`9bef866c1128c80c34b4505ad4e88269ee82454e432bde1686261144ed245766`.
Use a new version for revisions. See the
[pilot spec](../../docs/derivative-pilot-readiness.md) for the checks and scope.
