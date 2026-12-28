# espalier

Rust implementation of Trellis's Git-native specs and plans workflow, backed by Rhizome's lock, JSONL, Turso index, output, and UI primitives.

## Storage compatibility

Espalier reads and writes its JSONL and Markdown artifacts under `.espalier/`. Record fields use a camelCase JSON contract (`createdAt`, `updatedAt`, `completedAt`, `completionSummary`); spec statuses are `draft`, `active`, and `done`, and plan statuses also include `blocked`. The derived Turso index is stored at `.espalier/index.db`.

## Commands

```sh
espalier init
espalier spec create auth-refresh --title "Refresh authentication" --objective "Renew expired tokens" --acceptance "Expired tokens renew"
espalier spec update auth-refresh --objective "Renew tokens safely"
espalier spec list --status active --json
espalier plan create auth-refresh-v1 --title "Implement refresh" --spec auth-refresh --summary "Add token renewal" --step "Implement refresh handling"
espalier plan start auth-refresh-v1
```

`--json` and `--robot` return one Trellis-compatible JSON result object on stdout.
