# Suite Phase 1 local scope — Espalier

Global authoritative contract: RogerNavelsaker/home PR #27 at `e7e96af220b406279a1c0c968d5a28e836cbb476`, global spec `suite-phase1`, plan `suite-phase1-rollout`, Seeds epic `main-96eb41`. This file captures the Espalier scope of global items #3 and #5; the global acceptance contract remains authoritative.

## #3 — ticket, verifier and receipt compatibility

Coordinator seed: `main-f3c9e1`. Extend the existing verifier and dispatch/receipt implementation in `src/features.rs` and `src/main.rs` per global spec section #3. Preserve legacy v1-ungated behavior, use the shared typed report and receipt contract, implement gated v1/v2 policy and commit validation with fail-closed error mapping, and retain schema-2 receipt fields. The transition guard must reject completion without explicit force where schema-2 tickets or receipts are present.

Local slice `suite-phase1-local-plan-53b59d` is blocked by owner `suite-phase1-local-plan-8dc2bc`. Entry: coordinator contract is landed and the merged rhizome source SHA is pinned by this repo. Exit: focused CLI acceptance covers legacy behavior, gated policy/commit validation, error classes, receipt preservation, and transition guard. Run `cargo test` plus focused cases in `tests/cli.rs`.

## #5 — Espalier stats consumer

Coordinator seed: `main-2b7200`. Adopt shared `--stats` output in Espalier per global spec section #5. Preserve the `stats` subcommand namespace. Count compact JSON and TOON envelope UTF-8 bytes exactly, including error and parse-error paths, and emit the report to stderr even when quiet suppresses stdout.

Local slice `suite-phase1-local-plan-7cfcb4` is blocked by owner `suite-phase1-local-plan-8dc2bc`. Entry: merged rhizome source SHA with the stats API is pinned and coordinator `main-f3c9e1` is landed. Exit: focused CLI checks cover byte counts, rounding, failures, quiet mode, parse errors and subcommand coexistence. Run `cargo test` and the focused stats acceptance checks.

## External dependencies and rollout gates

- Rhizome merge and source pin are external prerequisites. A candidate rhizome source revision is not a completed gate.
- Espalier packaging and installation are external work in `nixpkg-espalier`, tracked by global `main-ce6e98`. Before production schema-2 writes, install the new package on coordinator and workers.
- Production schema-2 writes also require global rollout sign-off `main-96f8ed` and activation `main-b68f68`, after source and package verification. Preserve the existing transition guard until activation.
- Orca fixture `main-e55a63` gates only the `orca-ops` parser; it is not an Espalier implementation prerequisite.

## Verification record

Local planning validation: `espalier validate --check-seeds`; `seeds graph`, `seeds insights`, `seeds find-cycles`; `git diff --check`. Implementation acceptance: `cargo test` and slice-specific CLI cases above. Record exact results and pinned source/package revisions on the owning local seeds.
