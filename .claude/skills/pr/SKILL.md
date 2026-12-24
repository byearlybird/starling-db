---
name: pr
description: Write a pull request's title and description in this repository, so the title is a valid Conventional Commit and the description says why the change exists, what it changes, and how it was checked. Use when opening a PR or rewriting a PR's title or description.
---

# Pull requests

PRs here are squash-merged. The PR title becomes the commit subject on `main` and the description becomes its body. So the title follows the same Conventional Commits rules that the `commit-msg` hook enforces, and the description is written for someone reading `git log` a year from now.

## Title

`type(scope)!: summary`

- **type:** `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`, `style`, `chore` or `revert`.
- **scope:** optional. Use the package or area the change is confined to, such as `core`, `cli`, `cloudflare` or `react`. Leave it out when the change spans several.
- **`!`:** add it when the change breaks the public API. Explain the break in the description.
- **summary:** imperative mood, lowercase first word, no trailing period. Say what the change does for the reader, not which files it touches: `fix(core): keep deleted fields deleted after a merge`, not `fix: update merge.ts`.

Check the title with the same rules as the hook, instead of judging it by eye:

```bash
echo "<title>" | bunx --no-install commitlint
```

## Description

Write in plain language: short sentences, one idea each, active voice. Leave out anything the diff already shows clearly.

1. **Why.** Open with the problem or the need, in one or two sentences. Link the issue, the failing run or the earlier PR that caused it.
2. **What changed.** Describe the approach, and any alternatives that were considered and rejected. For a change across several areas, use a short bold-labelled list.
3. **Behavior.** Say what users or callers will notice. Say "no behavior change" when that is the case. For a breaking change, say what callers must do.
4. **Checks.** List what was run and what it showed. Say plainly what was not checked and why, and name any failure that also happens on `main`.

Scale it to the change. A one-line fix can be two sentences. Add `## What changed`, `## Behavior` and `## Checks` headings only when the description is long enough to need them.

End with the attribution line that the session's instructions give for PR descriptions.

## Steps

1. Read the full diff against the base branch (`git diff main...HEAD`) and the commit messages. Base the title and description on the diff, not just the last commit.
2. If the diff does more than one thing, say so and suggest splitting it before opening the PR.
3. Draft the title. Pick the type from what the diff does: a `refactor` that changes behavior is a `fix` or a `feat`. Run the title through commitlint.
4. Draft the description. Before sending it, check that every claim in it matches the diff, and that it mentions every change a reader would care about.
5. Open the PR with `gh pr create --title ... --body-file ...`. To fix an existing PR, use `gh pr edit <number> --title ... --body-file ...`.
