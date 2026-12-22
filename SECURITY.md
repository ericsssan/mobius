# Security policy

Mobius is experimental. We welcome security reports affecting the latest release or `main`, covering the compiler, runtime, standard library, toolchain (`mobius`), and the language design in [`docs/spec.md`](docs/spec.md).

## Reporting a vulnerability

Do not open a public issue. Report privately through GitHub's **Report a vulnerability** button on the repository's Security tab (private vulnerability reporting). Include:

- what is affected (commit, command, platform);
- steps or a minimal program that reproduces it;
- the impact you expect.

We aim to acknowledge a report within 7 days and to agree a disclosure date with you, normally within 90 days. We publish security-fix releases off-cycle when the fixes are ready. Fixes are announced in a GitHub security advisory that credits the reporter unless you ask otherwise.

## Scope

What Mobius does and does not protect against is set out in the [threat model](docs/spec.md#22-threat-model). In scope, for example: Mobius code that escapes its capabilities, any way to write memory-unsafe code in Mobius, ways to bypass the trust file, lockfile hashes or the no-loophole rules, and miscompilation that removes bounds or overflow checks. Mobius v0.1.0 programs run without an OS sandbox, including when launched directly (`./target/app`). The OS sandbox and direct-binary self-sandboxing are planned for M2. Not in scope: an approved native Rust crate acting outside the capabilities passed to it but within the program's grant (an approved crate is trusted code; the M2 OS sandbox will limit it to the whole program's grant), and bugs in approved crates, which should be reported to their maintainers. Bypasses of the OS sandbox are in scope once it ships. The runtime's and std's own TLS, crypto and randomness code, and their use of the TLS provider, are in scope, including timing side channels. The TLS crypto provider is `aws-lc-rs` (with `aws-lc-sys`), the runtime's one allowed C-backed crate (its C core, AWS-LC, has FIPS 140-3 validation), pinned to an exact version and checksum in the runtime lockfile; changing that pin or the C-backed crate allowlist needs owner approval (`CODEOWNERS`, enforced when branch protection on `main` requires code-owner review). Flaws inside `aws-lc-rs`/`aws-lc-sys` themselves are an accepted risk: report them upstream to AWS-LC, and to us if they affect Mobius. User code and native packages may not use it (E1712).
