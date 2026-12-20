# Mobius

Mobius is an experimental programming language designed primarily for AI agents and agentic coding. The compiler is written in Rust and generates native code with Cranelift.

> **Status: experimental.** `mobius check <file|dir> [--json]` checks a file or a package directory (with `mobius.toml`) for syntax, name resolution, types, match exhaustiveness, moves and borrows, and module imports and visibility. The checker covers integers, booleans, strings, structs, enums, error unions, function types, the M1 capabilities (`Fs`, `Env`, `Clock`, `Stdio`), `Caps`, and std I/O handles (`File`, `Reader`, `Writer`), with the limits described in spec §10. `mobius build` and `mobius run` compile the M1 subset listed in spec §19 to a native executable; anything else fails the build with E1805. `mobius test [filter]` builds and runs each test of the M1 subset in its own process (spec §17). `mobius query type-at FILE:LINE:COL` prints the type at a position (spec §19), and `build`, `run`, `test` and `query` take `--json` for one JSON document on stdout (spec §20.3). Nothing else works yet beyond `mobius --version` and `mobius --help`. Versions before 1.0 make no stability promises.

## Design pillars

- **Learnable from one file.** The whole language spec and stdlib summary stay within roughly 30–50k tokens. [`docs/spec.md`](docs/spec.md) is the source of truth.
- **One way to write each thing.** One formatter with no options, no overloading, no macros, and no extension functions.
- **Ownership without lifetimes.** Each value has one owner, borrows only live in parameters and locals, and there is one elision rule. Cyclic data uses arenas with generational `Id<T>` handles.
- **Explicit errors and effects.** Error unions (`E!T`, `try`, `errdefer`), `Option<T>` instead of null, capabilities (`Fs`, `Net`, `Clock`, …) passed down from `main`, and compiler-checked `pure` functions whose signatures declare `panic` and `diverge`.
- **No unsafe, Rust-only native code.** Mobius has no `unsafe`, raw pointers or foreign-code interop of any kind. Low-level code lives in the Rust std and runtime or in native packages: Rust crates with `#![forbid(unsafe_code)]`, approved in a trust file outside the project. Native packages are Rust-only; the runtime has one C-backed TLS crate. Nothing silences a check. See the [threat model](docs/spec.md#22-threat-model) and [SECURITY.md](SECURITY.md).
- **Erlang-style processes.** Typed mailboxes, links, monitors, and supervisors. Panics kill only the current process.
- **Machine-readable tooling.** `mobius check --json` reports stable error codes, exact spans, and ready-to-apply fixes.

## Example

```
pub fn main(caps: Caps) !void {
    let users = try loadUsers(caps.fs, "users.json")      // List<User>, defined elsewhere
    for { name, email, .. } in users.iter().filter(u => u.age >= 18) {
        match email {                                     // email: &Option<String> (borrowed)
            Some(e) => print("Hello ${name} <${e}>"),
            None => print("Hello ${name}"),
        }
    }
}

enum Shape { Circle(r: f64), Rect(w: f64, h: f64) }

const PI: f64 = 3.141592653589793

fn area(s: Shape) f64 = match s {
    Circle(r) => PI * r * r,
    Rect(w, h) => w * h,
}
```

## Roadmap

- **M1:** the spec, plus a compiler for functions, `let`/`var`, structs, enums and `match`, `Option<T>` (with the generic enums it needs; M1 has no other way to express absence), error unions, `defer`, ints/bools/strings, move and borrow checks, the capabilities `Fs`, `Env`, `Clock` and `Stdio` with std I/O (`File`, `Reader`, `Writer`). Also `mobius build/run/test/check --json`, a first `mobius query`, error messages with fixes, the pipe operator `|>`, CI on macOS and Linux, and the [agent eval suite](docs/eval/README.md).
- **M2:** processes, typed mailboxes, links, supervisors (on OS threads), the rest of generics, native packages, the OS sandbox, the `Random` capability and `std.crypto` (TLS, `rustls` with the `aws-lc-rs` provider, lands with `Net`), effect tracking and `pure` functions, deterministic simulation tests with replay seeds, and dev hot reload (`mobius run --watch` via the Cranelift JIT).
- **M3:** comptime, derive, the formatter (`mobius fmt`, no options, enforced by `mobius check`), contracts, refined number types, property-based and snapshot tests, an MCP server, and layout sharing.
- **Later:** `mobius publish` with breaking-change detection, and supervisor-driven live upgrades with typed state migration.
- **Self-hosting (later):** a Mobius compiler written in Mobius, built by the Rust stage-0 compiler, with its own native backend in safe Mobius (x86-64, ARM64) replacing Cranelift once it matches it.

## Building

The Mobius runtime ships prebuilt with the `mobius` toolchain. Compiling and running Mobius code needs no C compiler, and Mobius code never passes through one (native packages need the Rust toolchain, not C). Linking programs still needs a system linker: on Linux it is typically reached through the `cc` driver, and on macOS it comes from the Xcode command line tools. A C compiler is needed only to build Mobius itself, because the runtime uses `aws-lc-rs`.

```
cargo build
cargo run -- --version
```

## Naming

Always "Mobius" or "the Mobius programming language". Packages publish as `mobius-lang`. This project is unrelated to the Rust agent framework that is also called mobius.

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 license, is dual-licensed as above, without any additional terms or conditions.
