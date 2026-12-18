# Mobius agent eval suite (design)

The eval suite measures how well AI agents write Mobius when given only [`docs/spec.md`](../spec.md). Its results guide design decisions: if a feature lowers first-try compile rates, it gets redesigned or cut. There is no harness code yet. The first tasks live in [`tasks/`](tasks/): they are check-graded (below) and `cargo test -p mobius-cli` verifies each one.

## Task format

Each task is a directory under `eval/tasks/<id>/`:

```
eval/tasks/001-word-count/
  task.toml        # metadata
  prompt.md        # what the model is asked to do
  starter/         # optional starting files (a mobius.toml plus src/)
  tests/           # hidden Mobius `test` blocks used for grading
  reference/       # a reference solution (never shown to the model)
```

`task.toml`:
```toml
id = "001-word-count"
milestone = "M1"            # earliest compiler milestone that can run it
features = ["strings", "map", "error-unions", "capabilities"]
kind = "write"              # write | fix | extend
max_fix_rounds = 5
timeout_secs = 60
```

`grade = "check"` marks a task graded by `mobius check` alone, for compiler milestones that cannot yet run tests: the run passes when the model's files check with no errors. Such a task has no `tests/` and lists `expect_codes`, the codes `mobius check` reports on the starter, in order.

Kinds:
- **write**: implement something from a description.
- **fix**: starter code fails `mobius check`; make it compile and pass the tests.
- **extend**: add a feature to working code without breaking its existing tests.

## How models get the spec

1. The system prompt contains the full `docs/spec.md` at the commit being evaluated, plus a fixed instruction block (tools available, output format). No other Mobius material is given. Models must not have network access.
2. The model works in a sandbox (the harness and `mobius` itself run under the OS sandbox, §10 of the spec) with `mobius check --json`, `mobius test`, and file read/write. A **fix round** is one cycle: the model edits files, then runs `mobius check` or `mobius test` and gets the output back.
3. The run ends when the hidden tests pass, `max_fix_rounds` is reached, or the timeout expires.
4. Each task runs N times per model (default 5) at a fixed temperature, with the spec commit and model ID recorded.

## Metrics

| Metric | Definition |
|---|---|
| First-try compile rate | Share of runs where the first submission passes `mobius check` with no errors |
| First-try test pass rate | Share of runs where the first submission passes all hidden tests |
| Final test pass rate | Share of runs that pass all hidden tests within `max_fix_rounds` |
| Fix rounds | Mean and median rounds to reach passing tests, counting only successful runs |
| Error code histogram | Count of each diagnostic code seen across all rounds, which shows which rules agents trip on |
| Loophole counts | Change in `counts` from `mobius check --json` (panic sites, catch sites, native calls); runs that raise them are flagged |
| Fix acceptance | Share of `machine-applicable` fixes that agents apply and that resolve the error |

Results are reported per task, per feature tag, and per model, and compared against the previous spec commit. A design change (a GitHub issue plus a design note) should include an eval delta whenever one is relevant.

## Check-graded tasks (M1 slice 1: syntax)

| Task | Kind | Trips |
|---|---|---|
| [101-newline-continuation](tasks/101-newline-continuation/) | fix | E0003: operators at the start of a line, including `catch` |
| [102-rust-habits](tasks/102-rust-habits/) | fix | `use`, `->`, `let mut`, `;`, postfix `?`, `::` (E0001, E0006–E0010) |
| [103-pipes-and-lambdas](tasks/103-pipes-and-lambdas/) | fix | E0005 pipe without a call, E0004 assignment in a lambda body, E0002 chained comparison |

## Example tasks

### 001-word-count (write, M1)
Write `pub fn main(caps: Caps) !void` that reads the file named by the first command-line argument and prints the 10 most frequent words, lowercased, as `word count`. Ties sort alphabetically. Exit with an error if the file is missing. Hidden tests call `countWords(text: &str) List<(String, i64)>`.
*Exercises:* capabilities (`Fs`, `Env`), `Map`, string iteration, error unions.

### 002-shapes (write, M1)
Define `enum Shape` with `Circle`, `Rect`, and `Triangle` (three side lengths), plus `pub fn area(s: &Shape) f64` and `pub fn perimeter(s: &Shape) f64`. A `Triangle` with invalid sides must make the constructor `pub fn triangle(a: f64, b: f64, c: f64) ShapeError!Shape` return `ShapeError.InvalidTriangle`.
*Exercises:* enums with payloads, `match`, explicit `pub` error sets.

### 003-borrow-fix (fix, M1)
The starter code moves a `List<User>` into a function and then uses it again (E0701). It also stores a `&str` in a struct field (E0703). Make it compile without changing the public signatures listed in the prompt, and keep all tests passing.
*Exercises:* ownership rules, borrows, choosing between `clone` and an owned `String`.

### 004-config-defaults (extend, M1)
Given a working config loader that parses `key=value` lines, add optional keys `timeout` (default 30) and `retries` (default 3). Return `ConfigError.BadValue(key, line)` for values that are not integers, and close the file on every path using `defer`.
*Exercises:* `Option<T>` handled with `match`, `defer`/`errdefer`, error payloads.

### 005-counter-process (write, M2)
Implement a counter process with a `CounterMsg` mailbox (`Inc`, `Get(reply)`, `Stop`), and a supervisor that restarts it when it panics on `Inc` with a negative amount. Hidden tests check that state resets after a restart and that `Get` replies.
*Exercises:* processes, typed mailboxes, supervisors, sendable messages.
