# Espalier Phase 1 local scope

Global contract: RogerNavelsaker/home PR #27 at `e7e96af220b406279a1c0c968d5a28e836cbb476`, global spec `suite-phase1`, plan `suite-phase1-rollout`, Seeds epic `main-96eb41`. This repo owns global items #3 and #5 only. Full contract, compatibility matrix and acceptance requirements are in `docs/plans/suite-phase1-spec.md` in the global planning reference.

## Local slices

- Owner: `suite-phase1-local-plan-8dc2bc`.
- #3 verifier and receipt compatibility: `suite-phase1-local-plan-53b59d`, coordinator `main-f3c9e1`.
- #5 Espalier stats consumer: `suite-phase1-local-plan-7cfcb4`, coordinator `main-2b7200`.
- The owner seed records scope and traceability; it is not a blocker. The #3 and #5 slices have no local dependency edge and can start independently after their documented external entry conditions. Each slice has its own exit and CLI acceptance evidence in its Seeds record.

## External dependencies and gates

Rhizome merge and source pin are external prerequisites; a candidate source revision does not pass the gate. Espalier package and installation are external work in `nixpkg-espalier`, tracked by `main-ce6e98`. Before production schema-2 writes, install the new package on coordinator and workers. Production writes also require rollout sign-off `main-96f8ed` and activation `main-b68f68`, after source and package verification. Preserve the transition guard until activation. Orca fixture `main-e55a63` gates only the `orca-ops` parser and is not an Espalier implementation prerequisite.

## Verification

Planning validation: `espalier validate --check-seeds`; Seeds `graph`, `insights`, `find-cycles`; `git diff --check`. Implementation acceptance: `cargo test` and the focused verifier and stats CLI cases in the local slice descriptions. Record exact commands, results, and source/package revisions on the owning local Seeds records.
