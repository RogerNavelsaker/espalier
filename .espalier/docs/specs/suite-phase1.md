# Espalier Phase 1 contract: verifier compatibility and stats

# Espalier Phase 1 local scope

Global contract: RogerNavelsaker/home PR #27 at `e7e96af220b406279a1c0c968d5a28e836cbb476`, global spec `suite-phase1`, plan `suite-phase1-rollout`, Seeds epic `main-96eb41`. This repo owns global items #3 and #5. `main-f3c9e1` is the downstream Espalier source/package milestone, not an entry prerequisite for the repo-local work.

## Local Seeds slices

- Owner and traceability: `suite-phase1-local-plan-8dc2bc`. It is not a blocker.
- #3 receipt and VerifyReport compatibility: `suite-phase1-local-plan-53b59d`, coordinator `main-f3c9e1`.
- #3 `features::guard` schema-2 transition behavior: `suite-phase1-local-plan-bf089d`.
- #3 gated verify and policy acceptance: `suite-phase1-local-plan-d86ba3`.
- #5 Espalier stats consumer: `suite-phase1-local-plan-7cfcb4`, coordinator `main-2b7200`.

Actual local artifact edges: receipt/VerifyReport compatibility blocks both guard transition behavior and gated verify because those slices consume the shared receipt schema/report contract. Guard and gated verify do not block each other. Stats has no local #3 dependency and can proceed independently after the Rhizome stats API is available. The slices can develop against reviewed Rhizome APIs; final validation requires the merged source pin.

## #3 acceptance map

The global #3 contract in the pinned global spec is authoritative. Local coverage is split as follows:

- Receipt/VerifyReport compatibility (`suite-phase1-local-plan-53b59d`): shared `rhizome::verify::{Receipt, VerifyReport}` serialization and round-trip; v1 receipt compatibility; v1-ungated receipt preservation for schema >= 2. Covers global #3 “Backward-compatible error mapping & typed report” and the v1-ungated compatibility requirements.
- `features::guard` transition (`suite-phase1-local-plan-bf089d`): ignores gated schema >= 2 receipts when checking for a v1 pass; fails closed without `--force` for schema-2 ticket or any matching schema-2 receipt, including mixed v1-pass plus v2 receipt; explicit force override. Covers the global #3 “Receipt schema, features::guard & gated done transition” requirements.
- Gated verify (`suite-phase1-local-plan-d86ba3`): v1-gated/v2-gated selection; trusted policy-only lookup; required `--spec-root`/`--policy-ref`, safe policy/target separation, commit binding and ancestry; ticket schema and command allow rules; environment and command execution; lock and receipt persistence; clean/stale/not_run/timeout/error mapping; fresh-only typed report. Covers global #3 execution matrix and gated acceptance cases.

Each slice records focused `tests/cli.rs` and unit acceptance cases plus `cargo test` in its Seeds description. Preserve the global detailed acceptance matrix rather than weakening it in local planning.

## Rhizome pin and actual dependencies

The current development pin is `d0acd6e069778c6c8b4d42deccc26ae1eb959f80`. The final source artifact step is to wait for global Rhizome seed `main-55b710` to land, obtain its exact merged `main` SHA, update the `rhizome` `git`/`rev` in `Cargo.toml`, regenerate `Cargo.lock`, and verify with `cargo metadata --locked` plus inspection that `Cargo.toml` and the lockfile resolve to the same exact SHA. Record the SHA and verification evidence on the local receipt/VerifyReport seed and owner. Do not treat a candidate or the old development pin as final evidence. This final pin is an external prerequisite of the downstream coordinator source/package milestone `main-f3c9e1` and package lane.

## External rollout gates

Package/install is external work in `nixpkg-espalier`, tracked by `main-ce6e98`; install the packaged Espalier on coordinator and workers before production schema-2 writes. Production writes also require source/package verification, explicit rollout sign-off `main-96f8ed`, and activation `main-b68f68`. Keep these separate from local implementation edges. Orca fixture `main-e55a63` gates only the `orca-ops` parser.

## Verification

Planning validation: `espalier validate --check-seeds`; Seeds `graph`, `insights`, `find-cycles`; `git diff --check`. Implementation acceptance: focused receipt, guard, gated verifier, and stats tests plus `cargo test`. Record command results and exact merged Rhizome SHA on the owning Seeds records.
