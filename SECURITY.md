# Security policy

Mobius is experimental and has no supported releases yet. Security reports are still welcome, for the compiler, runtime, standard library, toolchain (`mobius`), and the language design in [`docs/spec.md`](docs/spec.md).

## Reporting a vulnerability

Do not open a public issue. Report privately through GitHub's **Report a vulnerability** button on the repository's Security tab (private vulnerability reporting). Include:

- what is affected (commit, command, platform);
- steps or a minimal program that reproduces it;
- the impact you expect.

We aim to acknowledge a report within 7 days and to agree a disclosure date with you, normally within 90 days. Fixes are announced in a GitHub security advisory that credits the reporter unless you ask otherwise.

## Scope

What Mobius does and does not protect against is set out in the [threat model](docs/spec.md#22-threat-model). In scope, for example: Mobius code that escapes its capabilities, any way to write memory-unsafe code in Mobius, ways to bypass the trust file, lockfile hashes or the no-loophole rules, and miscompilation that removes bounds or overflow checks. This applies to binaries run directly (`./target/app`), which sandbox themselves. Not in scope: an approved native Rust crate acting outside the capabilities passed to it but within the program's grant (an approved crate is trusted code; the OS sandbox limits it to the whole program's grant), and bugs in approved crates, which should be reported to their maintainers. A way around the OS sandbox is in scope. TLS, crypto and randomness are pure Rust in std and the runtime (no foreign code or assembly); flaws in them, including timing side channels, are in scope. The TLS provider, `rustls-rustcrypto`, is experimental upstream and has not been audited (unlike `ring` or `aws-lc-rs`); the runtime pins an exact version.
