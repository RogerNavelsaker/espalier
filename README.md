# espalier

Espalier is a standalone Git-native tool for managing specifications and plans. It stores records and Markdown documents in each repository's `.espalier/` directory, with a local Turso index for fast queries. Rhizome provides shared storage, locking, output, and UI primitives.

## Storage format

Specs and plans are stored in `.espalier/specs.jsonl` and `.espalier/plans.jsonl`; associated Markdown documents live under `.espalier/docs/specs/` and `.espalier/docs/plans/`. Legacy documents under `.espalier/docs/` remain readable. IDs must contain only ASCII letters, digits, hyphens, and underscores. Changes append to the tracked `.espalier/events.jsonl`. Record fields use a camelCase JSON contract (`createdAt`, `updatedAt`, `completedAt`, `completionSummary`); spec statuses are `draft`, `active`, and `done`, and plan statuses also include `blocked`. The derived Turso index is stored at `.espalier/index.db`.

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

`event list` shows recorded changes, and `timeline [id]` filters them by artifact ID. `audit` reports blocked plans, plans referencing missing specs, and active artifacts unchanged for 30 days. `ready` lists draft and active plans. `search QUERY` searches artifact content, `stats` summarizes counts, and `prime` returns specs and plans for context. `completions SHELL` prints a shell script even when an output format is specified.

## Verification and cross-tool links

Acceptance entries beginning with `cmd:` are shell commands, run from the store root **only** by an explicit `espalier verify ID`. Other acceptance entries remain prose. For example, create a spec with `--acceptance 'cmd: cargo test'`, then run `espalier verify spec-id --json`. A plan uses the acceptance commands of its linked spec; verify each plan and spec separately. Verification records the command, exit code (null when terminated by a signal), UTC time, Git commit when available, and a content hash in `.espalier/receipts.jsonl`. The hash covers the artifact and linked spec content, the Git commit, and tracked and non-ignored untracked files; in a non-Git directory it covers files under the store root except `.git`, `.espalier`, and `target`. Git-ignored files are outside this fingerprint. A command that changes covered content leaves its receipt stale.

Results are `pass`, `fail`, `stale`, or `not_run`. Completion requires a current passing receipt for each machine-checkable criterion; `--force` bypasses this receipt check. Linked-plan lifecycle checks still apply. To prevent completion through an update that changes verified content, use `complete` for artifacts with machine-checkable criteria. Commands run with the invoking user's permissions; review them before invoking `verify`.

Use `espalier attach ID TOOL:TARGET --role ROLE`, where TOOL is `seeds`, `mulch`, `scion`, or `gh_pr` and ROLE is `tracks`, `informs`, `handoff`, or `delivers`. Attachments are stored in `.espalier/attachments.jsonl`. `espalier validate --check-seeds` checks attached Seeds IDs against `.seeds/issues.jsonl` when that file exists. `espalier dispatch ID --embed-context --json` returns a four-section brief and embeds attached Mulch records from `.mulch/expertise/*.jsonl` and the latest matching Scion record from `.scion/handoffs.jsonl`; it reports an error if requested context is missing. A plan's brief also includes attachments and acceptance criteria from its linked spec.
