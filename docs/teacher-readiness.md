# Offline teacher readiness

Direct Hyperagent is the primary dialogue-surface channel. The existing
Hermes/OpenRouter exact-1017 handoff is the pending reference/fallback.
[The rights registry](rights.md) tracks clearance separately per model and
channel.

## Direct Hyperagent task packs

Use an existing verified `problem.json`, a procedural correction
`dialogue.json`, and the simulator settings in `attempt-spec.json`. The settings
use `AttemptSpec` fields, with `seed` required and optional `correct`,
`misconception`, `level`, `persistence`, and `surface_style`. Export replays
the simulator and checks the dialogue's student turns and misconception
against it. The simulator rechecks the problem before replaying the attempt.

```sh
cargo run --offline --locked -p tutor-teachers -- export-task-pack \
  --model 'DeepSeek V4.1 Flash' --problem problem.json \
  --attempt-spec attempt-spec.json --dialogue dialogue.json --out task-pack.json
```

Each pack binds one row to one exact displayed model and `channel: hyperagent`.
The task allows wording changes only to the listed diagnosis and lower-level
hint turns. The problem, answer, student turns, misconception and closing
turn are fixed. Export prepares a local file for review.

For an already-recorded artifact, keep the exact returned JSON bytes as
`returned-artifact.json`. Its fields are `version` (1), `channel`, `model`,
`task_pack_sha256`, and `replacements`. Each eligible turn appears once with
`turn_index` and `content`. Record the actual observed selection in
`import-manifest.json` using these fields:

| Field | Value |
| --- | --- |
| `version` | `1` |
| `channel` | `hyperagent` |
| `model` | One exact displayed model label, matching the task pack and artifact |
| `task_pack_sha256` | SHA-256 of the original task pack bytes |
| `artifact_sha256` | SHA-256 of the original returned artifact bytes |
| `recorded_at` | RFC 3339 UTC timestamp such as `2026-12-17T00:00:00Z` |
| `thread_id`, `run_id` | Observed identifiers, omitted when unavailable |
| `serving_provider`, `served_revision` | Operator-reported values from evidence, omitted when unavailable |

```sh
cargo run --offline --locked -p tutor-teachers -- import-task-pack \
  --task-pack task-pack.json --artifact returned-artifact.json \
  --manifest import-manifest.json --out quarantine
```

Each import input and the exported task pack are bounded at 64 KiB. The
quarantined candidate and report can exceed that input limit. Import checks
exact selection and byte hashes,
replays the procedural baseline, checks allowed turn edits and saves all
three original files plus the quarantined candidate envelope and report. Exit code 2 means the
import succeeded and the candidate remains quarantined. Row provenance
retains the channel, model, recorded timestamp, available thread/run IDs,
artifact hashes and rights references. The assembler keeps this evidence in
its rejection output and excludes the candidate from train, validation and
test exports. Keep each model and channel in separate batches. Hashes bind
the files to the report. Provider identity, the reported selection and
meaning preservation still require independent evidence or review. Assembly
assumes trusted procedural inputs. Authenticating independently extracted and
falsely attributed rows would require a trusted record of each input row’s origin.

## Run from Hermes

Set Hermes's working directory to the root of this repository. Rust 1.99.1 and
the workspace's locked dependencies are required (see `rust-toolchain.toml`).
The existing workspace uses libzmq through the verifier; follow the repository
build setup. Once dependencies are cached, this command is fully offline:

```sh
cd /path/to/AI-ML-SWE-synthetic-tutor
cargo run --offline --locked -p tutor-teachers -- mock-smoke --out /tmp/tutor-teacher-smoke
```

Use a new output path each time; its parent must exist. Existing directories
are refused. No environment variables or API keys are needed. The command does
not inspect credentials, start Julia, or contact any teacher endpoint.

Inputs are built into the binary: the existing static
`crates/tutor-schema/tests/fixtures/problem.json` (power-rule derivative) and
`prompts/tutor-system-v1.txt`. This is **not** a fresh Julia generation run.
Rust's existing verifier recomputes the answer and replays the steps before
the mock drafts one correction and one confirmation. Production schema, policy
and answer-grounding checks then validate the drafts separately.
The correction wrongly applies the simple power rule to the entire polynomial
as a base, matching `derivatives.power_rule_overgeneralised`; the confirmation
extends the quadratic to a cubic. No taxonomy or topic mapping is changed.

Outputs under the chosen directory:

- `candidates.jsonl`: two **mock-only** envelopes containing the problem, draft,
  provider/model/route/vendor, fixture/config/dialogue SHA-256 hashes and versions.
- `report.json`: validation result, count, whole-file digest, and explicit blocked
  live-generation/training/export states. Identical inputs produce identical bytes.

These are disposable fixtures, not a pilot release or an 80/20 batch. The release
assembler rejects the envelopes. Extracted dialogues also fail with
`mock_teacher_not_exportable`; there is no flag to approve mock data for training.
Do not strip or relabel provenance to feed them into training or export.

## Pinned OpenRouter selection, without enabling it

`configs/teacher.deepseek.example.json` pins this pilot's intended selection:

| Field | Value |
| --- | --- |
| `provider` | `deepseek` |
| `model` | `deepseek/deepseek-v4.1-flash-1017` |
| `endpoint` | `https://openrouter.ai/api/v1` |
| `route` | `openrouter` |
| `serving_vendor` | `deepseek` |
| `api_key_env` | `OPENROUTER_API_KEY` |

The non-mock configuration must match this pin; other selections fail closed.
Routing references checked 2026-11-28: [OpenRouter API documentation](https://openrouter.ai/docs/api_reference/overview),
[model catalog entry](https://openrouter.ai/deepseek/deepseek-v4.1-flash-1017),
and [provider routing](https://openrouter.ai/docs/guides/routing/provider-selection).
Catalog presence and API configuration are not rights clearance or a runtime test.

`api_key_env` is the environment variable **name** `OPENROUTER_API_KEY` only,
owned by Hermes for a future authorized call. Do not put a key in JSON. No
environment value is read, stored or logged by this implementation.
Unknown fields, embedded URL credentials, URL query strings and fragments fail.

```sh
cd /path/to/AI-ML-SWE-synthetic-tutor
cargo run --offline --locked -p tutor-teachers -- check-config \
  --config configs/teacher.deepseek.example.json
```

Success means only that the configuration and pilot pin are valid. Passing that same file
to `mock-smoke` fails before output creation; it never silently falls back to mock.

Before any future live call/run: resolve RM-2500 with reproducible terms
snapshots and exact model/route/vendor pins, approve the generation spec and the
run. Training and release export stay blocked until the exact route is cleared.
This pilot selects OpenRouter explicitly; it does not change `docs/rights.md` or
grant the selected route permission to generate training data.
This slice makes no claim that current terms permit a provider or route. It does
not configure Hermes authentication or provide a live-generation switch.

## Hermes request/response handoff (offline rehearsal)

The only existing transport, `tutor-wire`, serves Julia math operations. Teacher
wording uses local JSON files instead, keeping verification separate from drafting.
Run the following from the repository root; every command stays offline even
with the future DeepSeek config. `mock-response` always labels its output synthetic.

```sh
cd /path/to/AI-ML-SWE-synthetic-tutor
tutor_handoff_dir=$(mktemp -d /tmp/tutor-handoff.XXXXXX)
cargo run --offline --locked -p tutor-teachers -- prepare-request \
  --config configs/teacher.deepseek.example.json --out "$tutor_handoff_dir/request.json"
cargo run --offline --locked -p tutor-teachers -- mock-response \
  --request "$tutor_handoff_dir/request.json" --out "$tutor_handoff_dir/response.json"
cargo run --offline --locked -p tutor-teachers -- replay-response \
  --request "$tutor_handoff_dir/request.json" --response "$tutor_handoff_dir/response.json" \
  --out "$tutor_handoff_dir/replay"
```

**The last command deliberately exits 2:** valid replay, admission blocked.
Exit 1 means invalid input, failed verification/validation, or I/O failure.
Prepare/mock-response return 0 on success. These commands refuse existing output
files/directories. Omitting `--config` on `prepare-request` uses the offline mock.
Request and mock-response JSON are written to sibling temporary files and
published only after the complete write, without overwriting existing paths.
Ordinary write failures remove the temporary file and leave the destination
absent. Standalone file preparation remains available beyond the platforms
supporting directory publication below. On Unix, published JSON keeps ordinary
file-creation permissions (`0666` filtered by the caller’s umask).
Replay and mock-smoke stage both output files in a temporary sibling directory and publish
the complete directory with one no-replace move. Existing files, directories
(including empty ones), and symlinks are refused, even if created during staging.
Staging errors remove the temporary directory and leave the destination absent,
so the same output path can be retried. Linux/Fedora/WSL uses a stateless
no-replace directory rename requiring parent write/search permission, not listing.
Native Windows uses `atomicwrites::move_atomic`: its Windows implementation calls
[`MoveFileExW`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)
with `MOVEFILE_WRITE_THROUGH`, without replacement or cross-volume copy flags.
The move arguments use Rust's [absolute path normalization](https://doc.rust-lang.org/std/path/fn.absolute.html)
before adding extended-length drive/UNC prefixes. This normalizes the full ordinary
path, including trailing dots/spaces, while preserving explicitly verbatim paths.
It queries no filesystem handles or ancestors and does not require the destination
to exist. Both staging names and destinations can cross the raw `MAX_PATH` limit.
Native regressions cover ordinary aliases, verbatim/UNC conversion without network
access, and long staging/destination paths; Windows and SMB execution remain unverified.
The staged directory is on the same volume as the destination. Windows success,
retry and existing-destination tests remain enabled; they are **not verified on
Windows here** (only a Linux toolchain/runner was available). The existing repo
build guide still recommends WSL because of its native MinGW/libzmq constraint;
this publication change does not resolve or configure that build prerequisite.
Other platforms and unsupported filesystems fail without publishing or disabling
later attempts. The unsupported-backend cleanup path is tested on Linux as well.
Abrupt termination can leave a temporary
sibling; crash durability is not guaranteed. Consumers should read only the
requested output directory, not `.tutor-artifacts-*` staging directories.

If you already have a working native Windows Rust/libzmq build, the equivalent
offline rehearsal in PowerShell is below. These Windows commands have not been
run here; WSL users can use the Bash commands above.

```powershell
Set-Location 'C:\path\AI-ML-SWE-synthetic-tutor'
$handoff = Join-Path ([System.IO.Path]::GetTempPath()) ('tutor-handoff-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $handoff | Out-Null
cargo run --offline --locked -p tutor-teachers -- prepare-request --config configs/teacher.deepseek.example.json --out "$handoff\request.json"
cargo run --offline --locked -p tutor-teachers -- mock-response --request "$handoff\request.json" --out "$handoff\response.json"
cargo run --offline --locked -p tutor-teachers -- replay-response --request "$handoff\request.json" --response "$handoff\response.json" --out "$handoff\replay"
# Expected $LASTEXITCODE: 2 (valid replay, admission blocked).
```

`request.json` contains a SHA-256 `request_id` bound to its version-2 `payload`:
teacher selection, instruction, verified static problem, and fixed correction
dialogue. Regenerate older handoff files after changes to routing, fixture or
digest encoding; replay accepts only this implementation's exact payload.
`send_authorized` is always false: producing a file grants no permission
to send it. Replaying recomputes the fixture and checks the whole request against
this implementation; editing/re-hashing its problem, policy or approval fails.
The embedded draft is already marked `mock_teacher_surface`; extracting it with
its matching verified problem still fails release admission. Quality checks use
an in-memory copy and never write or return a draft with an admissible marker.

After rights and explicit run approval are resolved outside this rehearsal,
Hermes can give the request file to the selected teacher with its existing
provider tooling and save the returned JSON text as `response.json`. No repo
HTTP client or additional adapter code is needed for this **bounded wording
handoff**. Do not change the unsent artifact's `send_authorized` field. This
implementation offers no provider invocation or authorization mechanism.

For the OpenRouter config, `payload.openrouter_provider` contains the intended
OpenRouter request-body `provider` options:

```json
{"only": ["deepseek"], "allow_fallbacks": false}
```

These options are immutable and covered by the request hash. When a future call
is authorized, Hermes must preserve them as the API body's `provider` field,
along with the pinned model and base URL. **This offline runner does not enforce
or verify what Hermes actually sends.** Check that Hermes's selected provider
tool can pass these options unchanged before approving a live run; if it cannot,
that is a runner-capability blocker, not permission to silently use defaults or
fallbacks. No automatic route/model fallback is implemented here. Mock requests
carry `openrouter_provider: null`.

The response is the JSON object requested by `payload.instruction`:

- `version`: 2; `request_id`: copy exactly from the request.
- `teacher`: copy `payload.teacher` exactly, including model/endpoint/route/vendor.
- `origin`: `recorded` for saved teacher output; `synthetic_mock` for the offline
  fixture. This is caller-declared provenance, not proof of provider execution.
- `replacements`: exactly two objects, each containing `turn_index` and `content`,
  covering indices 2 and 4 once each (diagnosis and L1 hint). Wording is limited to
  4096 bytes per turn. Unknown/duplicate fields and inputs over 64 KiB fail.

Save the assistant's JSON content, not an entire provider-specific API envelope.
The original problem, verification, system/student turns, closing answer, labels,
roles and hint levels are immutable. Production checks reject structural errors
and detected early answers; they do not establish pedagogical equivalence or
replace independent review of future teacher wording.

`replay/candidate.json` is quarantined. Its provenance binds the request ID,
request/response file hashes, teacher, response origin, fixture and dialogue.
`dialogue_sha256` hashes the nested dialogue object encoded as compact UTF-8 JSON
with recursively sorted object keys and no whitespace (`serde_json::Value`
serialization). The request ID uses the same encoding for `payload`. Hashes of
request, response and candidate files instead cover their exact on-disk bytes.
This is the repository's JSON encoding, not a general RFC 8785 canonicalizer;
copy the emitted request ID into responses rather than recomputing it in Hermes.
It also records the intended provider options and keeps both
`provider_execution_verified` and `routing_execution_verified` false. Echoed
metadata does not prove the serving provider or routing actually used.
`replay/report.json` binds the candidate file hash and reports the actual release
admission rejection. Synthetic responses permanently retain the row generator
`mock_teacher_surface` and rejection `mock_teacher_not_exportable`, including
after extraction. Recorded responses use `deferred_teacher_surface` and
`teacher_admission_blocked`. Both remain ineligible for release assembly. Missing rights
evidence or run approval cannot be supplied as a response flag; such fields are
rejected, and there is no admission override. Even a valid recorded response stays blocked pending exact route clearance.

The full RM-2503 pilot still needs complete topic coverage, native Rust/Julia
generation/verification, release assembly, held-out checks, review evidence and
export. Existing stack #46 → #47 → #48 owns the local procedural/secant proof;
this independent prerequisite neither closes those issues nor changes that stack.

## Verify

```sh
cargo test --offline --locked -p tutor-teachers -p tutor-build
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
```

The CLI tests cover repeatability, live-provider refusal, invalid/secret-shaped
config rejection, existing-output protection and export rejection. They also
exercise synthetic and recorded-shaped replay, request/teacher/version mismatches,
forbidden/duplicate/missing turn edits, early answers, size limits, forged requests
and attempted approval fields. Recorded-shaped tests use invented wording only.
Separate checks reject forged math and wrong closing answers.
