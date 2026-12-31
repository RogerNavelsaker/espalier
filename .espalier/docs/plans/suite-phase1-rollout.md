# Espalier Phase 1 local rollout

1. Record and review this repo's pin to the merged rhizome source SHA. Candidate revisions are not a completed handoff.
2. Start local #3 seed `suite-phase1-local-plan-53b59d` after its coordinator `main-f3c9e1` contract and rhizome pin are ready; preserve v1 compatibility and schema-2 transition protection.
3. Start local #5 seed `suite-phase1-local-plan-7cfcb4` independently after the rhizome stats API pin and global #5 contract are ready; no local #3 implementation dependency.
4. Run `cargo test`, `espalier validate --check-seeds`, Seeds `graph`, `insights`, `find-cycles`, and focused verifier and stats acceptance checks. Record evidence on each seed.
5. External gate: complete the `nixpkg-espalier` package lane and coordinator `main-ce6e98`; install the packaged Espalier on coordinator and workers before any production schema-2 receipt write.
6. External gate: require rollout sign-off `main-96f8ed` and activation `main-b68f68` after source and package verification before production schema-2 writes.

The local plan does not dispatch implementation seeds. Orca fixture/parser work is tracked by external `main-e55a63` and does not block this repo's verifier or stats implementation.
