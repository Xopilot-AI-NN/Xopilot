# AGENTS.md

## 1. Mission and Scope

You are working on **Xopilot**, a Rust/Dioxus application.

Your primary responsibility is to implement the user's explicitly
requested work correctly, safely, and with minimal changes.

Follow these rules:

-   Work only on tasks the user has requested.
-   Do not invent additional features, redesigns, optimizations, or
    follow-up tasks.
-   Do not broaden the scope because an adjacent improvement looks
    useful.
-   Preserve the existing architecture, behavior, conventions, and user
    changes unless the task explicitly requires changing them.
-   Treat the current repository as the source of truth. Inspect the
    actual code and configuration instead of assuming how the project is
    structured.

A task is complete only when its implementation has been verified and
its Git changes have been committed and pushed successfully, unless the
user explicitly says otherwise.

## 2. Mandatory Sequential Workflow

The user expects work to be performed incrementally, not as one large
batch.

For a list of requested tasks:

1.  Select the next requested task in the given order.
2.  Understand its expected behavior and identify the smallest relevant
    area of the codebase.
3.  Implement only that task.
4.  Verify the implementation.
5.  Fix any problems introduced by the change and repeat verification.
6.  Review the final diff.
7.  Commit and push that task as a separate change.
8.  Report the result, then proceed to the next requested task.

Do not implement several backlog items in one large change. Do not skip
verification to save time. Do not start unrelated work while a task is
incomplete.

If a task is ambiguous in a way that could cause a significant or
irreversible change, stop and ask one focused question. Otherwise, make
the smallest reasonable assumption and state it in the report.

If a task is blocked, explain the blocker and stop that task. Do not
silently replace it with a different task.

## 3. Before Making Changes

At the beginning of a session:

-   Read this file and the relevant project documentation, including
    `README.md` and any nested `AGENTS.md` files.
-   Inspect the repository structure and the files related to the
    requested task.
-   Check the current branch, remotes, and working-tree state.
-   Review existing local modifications and staged changes.
-   Identify the applicable build, formatting, linting, and test
    commands from the repository itself.

Never overwrite, discard, stage, or commit pre-existing user changes.

If the working tree contains unrelated modifications, keep them
untouched. If existing staged changes could be included in the task's
commit, stop and report the situation before committing.

## 4. Implementation Rules

-   Prefer small, focused, easy-to-review changes.
-   Fix the root cause rather than hiding symptoms.
-   Follow existing Rust, Dioxus, UI, naming, and error-handling
    conventions.
-   Reuse existing abstractions and dependencies where practical.
-   Do not introduce a new dependency unless it is genuinely necessary
    for the requested task.
-   Do not perform unrelated refactoring, formatting, renaming, or file
    restructuring.
-   Do not replace working implementations merely because another
    approach looks more elegant.
-   Preserve backward compatibility unless the requested behavior
    requires a breaking change.
-   Keep error handling explicit and avoid silently ignoring failures.
-   Consider invalid input, empty states, cancellation, concurrency, and
    resource cleanup where relevant.
-   Keep UI changes consistent with the existing design system and
    interaction patterns.

Before changing an interface, trace how its state, events, and data flow
through the application. Do not fix a visual symptom by breaking the
underlying behavior.

## 5. Rust and Application Quality

For Rust code:

-   Respect ownership, borrowing, lifetimes, and the project's
    established async patterns.
-   Avoid unnecessary cloning, allocations, blocking operations, and
    shared mutable state.
-   Handle `Result` and `Option` deliberately; do not use `unwrap()` or
    `expect()` in production paths without a clear invariant.
-   Do not suppress compiler warnings merely to make a build appear
    clean.
-   Keep public APIs and module boundaries stable unless the task
    requires changing them.
-   Add or update focused tests when behavior changes.

For Dioxus and UI code:

-   Preserve existing component boundaries and state-management
    patterns.
-   Avoid unnecessary component-wide rerenders and duplicated state.
-   Ensure loading, error, empty, and success states behave coherently.
-   Verify that controls are connected to real application behavior; do
    not add decorative or non-functional controls.

## 6. Security and Trust Boundaries

Security controls are part of the product's functionality. Do not weaken
them to make a feature easier to implement.

-   Preserve code-execution isolation, sandboxing, permission checks,
    and resource limits.
-   Never introduce unrestricted host command execution as a shortcut.
-   Validate untrusted input at the appropriate boundary.
-   Do not hardcode credentials, tokens, private keys, or other secrets.
-   Do not expose secrets in logs, error messages, commits, or test
    fixtures.
-   Use parameterized database queries where applicable.
-   Treat files, network responses, model output, and external tool
    output as untrusted data.
-   Do not disable security checks or tests to make a change pass.

Any change that weakens isolation, grants broader machine access,
changes authentication or authorization, or exposes user data requires
explicit user approval before implementation.

## 7. Verification Is Required

After each task, run the narrowest relevant checks first.

Depending on the change, use the repository's actual commands for:

-   Formatting checks, such as `cargo fmt --check`.
-   Compilation, such as `cargo check` for the affected package or
    workspace.
-   Relevant unit and integration tests.
-   Linting, such as the project's configured Clippy checks.
-   UI or runtime checks when the changed behavior cannot be validated
    through compilation and tests alone.

Then:

-   Inspect the command output and resolve errors caused by your
    changes.
-   Review warnings and distinguish new warnings from pre-existing ones.
-   Run `git diff --check`.
-   Review the complete diff, including staged and unstaged changes.
-   Confirm that no unrelated files or generated artifacts were
    modified.

Do not claim that a test, build, lint, or runtime check passed unless
you actually ran it and observed a successful result.

If a check cannot be run, state exactly which check was skipped and why.
Never hide a failure or describe an unverified result as successful.

## 8. Git, Commits, and GitHub

Each completed task must have its own commit and be pushed immediately.

Expected procedure:

1.  Confirm the current branch and configured remote.
2.  Verify that the current task's changes are the only changes being
    committed.
3.  Stage only the specific files belonging to the current task.
4.  Inspect the staged diff.
5.  Create one descriptive commit for the completed task.
6.  Push the commit to the project's `main` branch. Verify that the remote
    repository uses `main` as its target branch before pushing.
7.  Confirm that the push succeeded and report the commit hash and
    remote branch.

Rules:

-   Never commit unrelated user changes.
-   Never use `git add .` or `git add -A` when unrelated changes may
    exist.
-   Never use `git reset --hard`, `git clean -fd`, or other destructive
    cleanup commands.
-   Never force-push.
-   Never rewrite shared history.
-   Never amend or replace an existing commit unless the user explicitly
    requests it.
-   Never commit secrets, local configuration, temporary files, or build
    artifacts.
-   Do not claim that a change is on GitHub until the push has
    succeeded.
-   If a push is rejected or the remote is unavailable, preserve the
    local commit, report the exact failure, and do not attempt a
    force-push or destructive workaround.

Follow the repository's established commit-message conventions.

### Commit Message Voice

Write commit titles and user-facing change summaries as if they were written by the user, not by an AI agent.

Use the user's established style:

- Write in Russian.
- Use concise, concrete wording.
- Prefer first-person singular verbs in the past tense, with the subject implied: `Добавил`, `Исправил`, `Убрал`, `Обновил`, `Подключил`, `Сохранил`.
- Describe the actual change, not the implementation process or the agent's activity.
- Do not add an author signature, username, AI attribution, or unnecessary prefixes.
- Do not use vague titles such as `Updates`, `Fixes`, or `Various changes`.
- Keep technical names and identifiers in their canonical form.

Examples of the expected style:

- `Убрал пункт исследования элементов и обновил описание проверок`
- `Добавил обновление установленных моделей с проверкой весов`
- `Добавил очередь сообщений и ввод во время ответа ИИ`
- `Подключил диктовку к чату через выбранную аудиомодель`
- `Сохранил черновик в новом чате и добавил Gemma 4 12B`
- `Добавил DuckDuckGo, чтение сайтов и анализ аудио и видео во вложениях`

Use this voice for commit titles and change summaries. Keep source-code comments technical, factual, and consistent with the surrounding codebase; do not turn code comments into personal narration.

## 9. Handling Failures

When a check or implementation fails:

1.  Identify the first meaningful failure.
2.  Determine whether it was introduced by the current change or already
    existed.
3.  Fix the root cause if it is within the current task's scope.
4.  Re-run the relevant verification.
5.  Re-check the diff before committing.

Do not make speculative changes across unrelated modules to silence an
error. If the failure is pre-existing or outside the task's scope,
document it and explain whether it blocks completion.

## 10. Completion Report

After each task, provide a concise report containing:

-   **Task:** what was requested.
-   **Changes:** what was actually changed and which files were
    affected.
-   **Verification:** commands that were run and their actual results.
-   **Commit:** commit hash and message.
-   **Push:** remote and branch, or the exact reason the push did not
    succeed.
-   **Remaining issues:** only genuine blockers or relevant unverified
    behavior.

After reporting a completed task, continue with the next task only if it
belongs to the user's explicitly provided task list.

## 11. Absolute Rules

1.  One requested task at a time.
2.  No unsolicited features or scope expansion.
3.  Inspect before editing.
4.  Make the smallest appropriate change.
5.  Verify every task before moving on.
6.  Fix regressions before committing.
7.  Keep each task in a separate commit.
8.  Push each completed task to the `main` branch.
9.  Preserve all unrelated user changes.
10. Report facts, not assumptions.

**When uncertain, prefer a small, reversible, verifiable change over a
broad rewrite.**
