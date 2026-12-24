# Contributing

Language changes go through a GitHub issue plus a design note approved by the owner. The specification is `docs/spec.md`.

## The reject set

`crates/mobius-check/src/reject_set_tests.rs` holds wrong programs and the diagnostic code each one should get. To add a case, give it a unique name, the number of its public issue, the code, a prelude, the wrong program and a valid control close to it.

- Put it in `REJECTED` and raise `REJECTED_COUNT` if the checker reports exactly that code. Put it in `STILL_ACCEPTED` and raise `STILL_ACCEPTED_COUNT` if the checker accepts it.
- When a change makes the checker report a listed case, the test fails: move the case to `REJECTED`, raise `REJECTED_COUNT` and lower `STILL_ACCEPTED_COUNT`.
- A case never moves from `REJECTED` to `STILL_ACCEPTED`. `STILL_ACCEPTED_COUNT` rises only when a newly found case is added, never for a regression.
- Do not add a case to `STILL_ACCEPTED` that no public issue covers.

The counts for release notes come from:

```
cargo test -p mobius-check --lib reject_set -- --nocapture
```
