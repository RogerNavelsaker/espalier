# Espalier Phase 1 local rollout

Global source contract: RogerNavelsaker/home PR #27 at `e7e96af220b406279a1c0c968d5a28e836cbb476`; global spec `suite-phase1`, plan `suite-phase1-rollout`, epic `main-96eb41`.

1. Start receipt/VerifyReport compatibility seed `suite-phase1-local-plan-53b59d` against the reviewed Rhizome API. Preserve v1 behavior and shared receipt serialization.
2. After that receipt schema/report artifact is available, run `suite-phase1-local-plan-bf089d` for `features::guard` and `suite-phase1-local-plan-d86ba3` for gated verify independently; neither slice depends on the other. The coordinator milestone `main-f3c9e1` is downstream of this Espalier source/package output.
3. Run #5 stats seed `suite-phase1-local-plan-7cfcb4` against the reviewed candidate Rhizome stats API independently; local development does not wait for a merged source pin or any #3 slice. Require the exact merged `main-55b710` SHA in `Cargo.toml`/`Cargo.lock` and verified source pin as final evidence.
4. After global Rhizome `main-55b710` lands, obtain its exact merged `main` SHA, update `Cargo.toml` Rhizome `git`/`rev`, regenerate `Cargo.lock`, and verify both pin records agree with `cargo metadata --locked` plus lockfile source inspection. Record SHA and output as source pin evidence. Current `d0acd6e069778c6c8b4d42deccc26ae1eb959f80` is a development pin only.
5. Run `cargo test`, `espalier validate --check-seeds`, Seeds `graph`, `insights`, `find-cycles`, and slice-specific acceptance checks. Record evidence on each slice and owner.
6. External gate: complete the `nixpkg-espalier` package lane and coordinator install seed `main-ce6e98`; install the packaged verifier on coordinator and workers before production schema-2 writes.
7. External gate: after source and package verification, require sign-off `main-96f8ed` and activation `main-b68f68` before any production schema-2 write.

The local plan does not dispatch implementation seeds. Orca fixture/parser work is tracked by external `main-e55a63` and does not block Espalier implementation.
