# espalier

Espalier is a standalone Git-native tool for managing specifications and plans. It stores records and Markdown documents in each repository's `.espalier/` directory, with a local Turso index for fast queries. Rhizome provides shared storage, locking, output, and UI primitives.

## Storage format

Specs and plans are stored in `.espalier/specs.jsonl` and `.espalier/plans.jsonl`; associated Markdown documents live under `.espalier/docs/`. Record fields use a camelCase JSON contract (`createdAt`, `updatedAt`, `completedAt`, `completionSummary`); spec statuses are `draft`, `active`, and `done`, and plan statuses also include `blocked`. The derived Turso index is stored at `.espalier/index.db`.

## Commands

```sh
espalier init
espalier spec create auth-refresh --title "Refresh authentication" --objective "Renew expired tokens" --acceptance "Expired tokens renew"
espalier spec update auth-refresh --objective "Renew tokens safely"
espalier spec list --status active --json
espalier plan create auth-refresh-v1 --title "Implement refresh" --spec auth-refresh --summary "Add token renewal" --step "Implement refresh handling"
espalier plan start auth-refresh-v1
```

`--json` and `--robot` return a single JSON result object on stdout.
