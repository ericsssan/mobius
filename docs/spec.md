# The Mobius Programming Language — Specification

Version 0.1 (draft). Status: experimental, no stability promise before 1.0.

Mobius is a statically typed, compiled language designed primarily for AI agents. Goals: one way to write each thing, ownership without lifetime syntax, explicit errors and effects, Erlang-style processes, and machine-readable diagnostics. The compiler is written in Rust and generates native code with Cranelift.

This document is normative. Semantics are defined here, not by the generated code. Each section is tagged with the milestone that implements it: **[M1]**, **[M2]**, **[M3]**, or **[Later]**. Open design questions are listed in §23. Mobius has no `unsafe`: no Mobius source can perform a memory-unsafe operation, and native code is Rust only (§16, §21, §22).

Notation: grammar uses EBNF (`|` choice, `[ ]` optional, `{ }` zero or more, `( )` grouping, `"x"` literal token). `✓` marks accepted code, `✗` marks code the compiler rejects, with the error code.

---

## 1. Source files and lexical structure [M1]

### 1.1 Encoding
Source files are UTF-8, extension `.mob`. A file is a module (§15).

### 1.2 Comments
```
// line comment
/// doc comment, attached to the next item (used by `mobius doc`)
```
There are no block comments.

### 1.3 Newlines and statement termination
There are no semicolons. A newline ends a statement **unless** the line's last token is one of:
- a binary operator (`+ - * / % +% -% *% == != < <= > >= && || catch = += -= *= /= %= & | ^ << >> ..  ..=`),
- `,` `(` `[` `{` `.` `=>` `:`,

or the next line's first non-blank token is `.` (method-chain continuation). Newlines inside `( )` and `[ ]` are ignored. Inside `{ }` newlines separate statements/fields/arms; `,` may also separate.

```
let total = price +
    tax                          // ✓ continues: line ends with `+`
let names = users
    .filter(u => u.active)       // ✓ continues: next line starts with `.`
    .map(u => u.name.clone())
let x = a
    + b                          // ✗ E0003: a line starting with any binary operator, `+` included
let y = a
    - b                          // ✗ E0003: line starts with an operator after a complete statement
let y2 = a -
    b                            // ✓ the fix: operator at the end of the line
fn dist(x: i64) i64 {
    log(x)
    (-x).max(x)                  // ✓ a statement starting with prefix `-` is parenthesized
}
```
A line whose first token is a binary operator (including `-`, `&` and `&mut`, which are also prefix operators) is rejected with E0003 (fix: move the operator to the end of the previous line); it is never silently parsed as a new statement. A statement that starts with a prefix `-`, `&` or `&mut` is written in parentheses (`(-x).max(x)`); method receivers never need `&`/`&mut` (§7.2). A line ending with `catch` continues like any binary operator; a line starting with `catch` is E0003 (§2.1).

### 1.4 Identifiers and keywords
```
ident = (letter | "_") { letter | digit | "_" }      // letter = Unicode XID_Start; ASCII recommended
```
Reserved keywords:
```
as break catch comptime const continue data defer dyn effects else ensures enum errdefer error
escaping false fn for if impl import in let loop match ok pub pure requires return
self Self struct test trait true try type var while
```
Keywords stay reserved everywhere, including after `.`: `u.ok` is E0001, so a field cannot be named `ok`, `type` or `match` (map outside names with `@json("...")`, §4.5).

Naming conventions (formatter warns, never changes meaning): `camelCase` functions/variables/fields/modules, `PascalCase` types/traits/enum cases, `SCREAMING_CASE` constants.

`_` is the wildcard pattern and cannot be read.

### 1.5 Literals
```
int_lit    = dec | "0x" hex {hex|"_"} | "0o" oct {oct|"_"} | "0b" bin {bin|"_"}
dec        = digit {digit | "_"}
float_lit  = dec "." dec [exp] | dec exp          exp = ("e"|"E") ["+"|"-"] dec
char_lit   = "'" (char | escape) "'"
string_lit = '"' { char | escape | "${" expr "}" } '"'
raw_string = '"""' ... '"""'                       // multi-line, no escapes, no templates; leading indent of closing line stripped
escape     = "\n" | "\t" | "\r" | "\0" | "\\" | "\"" | "\'" | "\$" | "\u{" hex{1,6} "}"
bool_lit   = "true" | "false"
```
A `.` after an integer is part of a float literal only when followed by a digit: `1.seconds` is `1` `.` `seconds`, and `1.5` is a float. After `.` in member position, a digit run is lexed as tuple indices: `t.0.1` is `t` `.0` `.1` (never the float `0.1`). Operators are lexed longest-match: `x!=y` is `x != y`; postfix unwrap followed by `=` must be written `(x!) == y`.

Integer literals have no suffix; their type comes from context, defaulting to `int` (i64). Float literals default to `f64`. A literal that does not fit its type is error E0101.

String templates: a string literal containing `${` is a **template** and has type `String` (owned); a literal without templates has type `&str` (static). Grammar: `template_part = "${" expr [ ":?" ] "}"`. The lexer tracks brace depth inside `${ }`, so nested string literals are allowed: `"${names.join(", ")}"`. `${x}` formats with `Display`, `${x:?}` with `Debug` (§6.6). `${` must be escaped as `\${` to appear literally.

### 1.6 Operators and punctuation
```
+ - * / %   +% -% *%   == != < <= > >=   && || !   & | ^ ~ << >>
= += -= *= /= %=   . |> ! ? & &mut => .. ..= ... : , ( ) [ ] { } @
```

---

## 2. Syntax grammar [M1 unless noted]

```
file        = { import } { item }
import      = "import" path [ "as" ident ]                       // §15
path        = ident { "." ident }

item        = { attribute } [ visibility ] ( fn_decl | struct_decl | enum_decl
            | trait_decl | impl_decl | const_decl | type_alias | distinct_decl | error_decl )
            | test_decl
attribute   = "@" ident [ "(" args ")" ]                          // e.g. @derive(...); none silences a diagnostic (§21)
                 // an `@ident(...)` is an attribute only when the next token is an item keyword,
                 // `pub`, `test`, or another attribute; otherwise it is a builtin call expression
visibility  = "pub" [ "(" "pkg" ")" ]

fn_decl     = [ "pure" ] "fn" ident [ generics ] "(" [ params ] ")" [ ret_type ] [ effects ] [ contracts ] fn_body
effects     = "effects" "(" ident { "," ident } ")"                 // `panic`, `diverge` (§3.1) [M2]
params      = param { "," param } [ "," ]
param       = [ "comptime" ] pattern ":" type [ "=" expr ]       // default value
            | [ "var" ] "self" [ ":" type ]                      // receiver, first only (§6.1)
ret_type    = [ err_set ] "!" type | type                        // `E!T`, `!T`, or `T`
err_set     = path { "|" path }                                  // `E1 | E2` (§8.1)
fn_body     = block | "=" expr
contracts   = { ( "requires" | "ensures" ) expr }                // [M3]

struct_decl = [ "data" ] "struct" ident [ generics ] "{" [ field { [","] field } [","] ] "}"
field       = { attribute } [ visibility ] ident ":" type [ "=" expr ]  // separate with newline or `,`
enum_decl   = "enum" ident [ generics ] "{" case { "," case } [","] "}"
case        = ident [ "(" field_list ")" ]                       // payload fields are named
field_list  = ident ":" type { "," ident ":" type }
error_decl  = "error" ident "{" case { "," case } [","] "}"      // an enum usable as an error set (§8)
trait_decl  = "trait" ident [ generics ] "{" { fn_sig | fn_decl } "}"
fn_sig      = [ "pure" ] "fn" ident [ generics ] "(" [ params ] ")" [ ret_type ] [ effects ]
impl_decl   = "impl" [ generics ] [ path [ generic_args ] "for" ] type "{" { [visibility] fn_decl } "}"
const_decl  = "const" ident [ ":" type ] "=" expr                // evaluated at comptime
type_alias  = "type" ident [ generics ] "=" type [ "in" expr ]      // `in range`: refined type (§4.10) [M3]
distinct_decl = "distinct" ident "=" type                        // module scope; see §4.7
test_decl   = "test" string_lit [ "for" "(" params ")" ] [ "deterministic" ] block   // §17; `deterministic` is contextual

generics    = "<" gparam { "," gparam } ">"                     // [M1 on enums; M2 elsewhere]
gparam      = ident [ ":" bound ] | "comptime" ident ":" type
bound       = path [ generic_args ] { "+" path [ generic_args ] }

type        = path [ generic_args ]                              // i32, User, List<User>
            | "&" type | "&mut" type                             // borrow (params/locals only, §7)
            | "[" "]" type                                       // slice
            | "[" expr "]" type                                  // fixed array, size is comptime
            | "(" type { "," type } ")"                          // tuple; "()" = void
            | [ "escaping" ] [ "pure" ] "fn" "(" [ type { "," type } ] ")" [ ret_type ]  // function type (§7.6)
            | "dyn" path [ generic_args ]                        // [M2]
generic_args= "<" type { "," type } ">"

block       = "{" { stmt } [ expr ] "}"                          // last expression is the value
stmt        = let_stmt | var_stmt | defer_stmt | expr | assign | item
let_stmt    = "let" pattern [ ":" type ] "=" expr
var_stmt    = "var" pattern [ ":" type ] "=" expr
defer_stmt  = ( "defer" | "errdefer" [ "|" ident "|" ] ) ( block | expr | assign )
assign      = place ( "=" | "+=" | "-=" | "*=" | "/=" | "%=" ) expr   // a statement, not an expression
place       = ident | "self" | place "." ident | place "." int_lit | place index
            | "(" postfix ")"                                    // postfix must have type &mut T: writes through it

expr        = lambda | binary
lambda      = ( ident | "(" [ lparam { "," lparam } ] ")" ) "=>" ( expr | block )
lparam      = pattern [ ":" type ]
binary      = binop_expr { catch_tail }                          // precedence table §2.1
binop_expr  = cast { binop cast }                                // no `catch`; binop includes `|>`
catch_tail  = "catch" ( ident "=>" ( binop_expr | block ) | binop_expr )   // §8.4; left-assoc, looser than every binary operator
cast        = unary { "as" type }                               // `-x as i64` is `(-x) as i64` (§2.1)
unary       = { "!" | "-" | "~" | "&" | "&mut" | "try" } postfix
postfix     = primary { "." ( ident | int_lit ) | call | index | "!" }
call        = [ generic_args ] "(" [ arg { "," arg } [","] ] ")"
arg         = [ ident ":" ] expr | "..." expr                    // named arg, spread
index       = "[" expr "]" | "[" [expr] ".." ["="] [expr] "]"    // slicing (no char indexing on strings)
primary     = literal | ident | "self" | "(" expr ")" | tuple | list_lit | struct_lit
            | block | if_expr | match_expr | for_expr | while_expr | loop_expr
            | "return" [ expr ] | "break" [ expr ] | "continue"
            | "comptime" ( block | expr )
            | "error" "." ident [ call ]                         // error value, set from context (§8.2)
            | "@" ident call                                     // builtin, e.g. @typeInfo(T)
list_lit    = "[" [ elem { "," elem } [","] ] "]"                elem = expr | "..." expr
struct_lit  = path "{" [ finit { "," finit } [","] ] "}"
finit       = ident [ ":" expr ] | "..." expr                    // shorthand `{ name }`, update `...old`
if_expr     = "if" cond block [ "else" ( if_expr | block ) ]
cond        = expr | "let" pattern "=" expr
match_expr  = "match" expr "{" arm { "," arm } [","] "}"
arm         = pattern [ "if" expr ] "=>" ( expr | block )
for_expr    = "for" pattern "in" expr block
while_expr  = "while" cond block
loop_expr   = "loop" block

pattern     = "_" | literal | range_pat | [ "var" ] ident
            | path [ "(" pattern { "," pattern } [ "," ".." ] ")" ]  // enum case; `Rect(..)` ignores all
            | "{" fpat { "," fpat } [ "," ".." ] "}"             // struct destructuring
            | "ok" "(" pattern ")" | "error" "." path [ "(" pattern { "," pattern } ")" ]
            | "error" ident                                      // error-union patterns (§8.4)
            | "(" pattern { "," pattern } ")"                    // tuple; one pattern without a comma is that pattern
            | "[" [ pattern { "," pattern } ] [ "," "..." ident ] "]" // slice
            | pattern "|" pattern
fpat        = ident [ ":" pattern ]
range_pat   = [ "-" ] literal ( ".." | "..=" ) [ "-" ] literal   // e.g. -10..=-1
```
A struct destructuring pattern must name every field or end with `..` to ignore the rest (E0503 otherwise). In `let`, a field ignored by `..` stays in the source. Local struct patterns and patterns on resolved iterator items require a struct (E0401 for a known non-struct type) and check each named field against the struct declaration, including its visibility. Use `..` for fields inaccessible from the current module. E0503 lists only visible field names.

**Struct literals in conditions.** In the head of `if`, `while`, `for ... in`, and `match`, a `path {` is never a struct literal; the `{` opens the body. Wrap a literal in parentheses there: `if p == (Point { x: 0, y: 0 }) { }`.

### 2.1 Operator precedence (highest first)
| Level | Operators | Assoc |
|---|---|---|
| 1 | postfix `.` call index `!` (unwrap an error union or panic, §8) | left |
| 2 | prefix `!` `-` `~` `&` `&mut` `try` | right |
| 3 | `as` | left |
| 4 | `*` `/` `%` `*%` | left |
| 5 | `+` `-` `+%` `-%` | left |
| 6 | `<<` `>>` | left |
| 7 | `&` | left |
| 8 | `^` | left |
| 9 | `\|` | left |
| 10 | `..` `..=` | none |
| 11 | `==` `!=` `<` `<=` `>` `>=` | none (chaining is E0002) |
| 12 | `&&` | left |
| 13 | `\|\|` | left |
| 15 | `\|>` (pipe) | left |
| 16 | `catch` | left |
| 17 | `=>` (lambda) | right |

`try` operand: see §8.3. Pipe [M1]: `x |> f(a)` is exactly `f(x, a)` and `x |> obj.m(a)` is `obj.m(x, a)`: the left operand becomes the first positional argument, evaluated first; the right operand must be a call (`x |> f` is E0005, fix-it `x |> f()`). Chains read left to right: `text |> trim() |> toUpper() |> print()`; `try` and `&` apply as usual (`try (&cfg |> load(caps.fs))`).

### 2.2 Generic-argument disambiguation
There is no turbofish. On `ident <`, the parser speculatively parses `generic_args`; it commits if the closing `>` is followed by `(` with no space between, `.`, `{` (struct literal), `)`, `,`, `]`, `}`, `=`, or end of line; otherwise `<` is less-than. `f<T>(x)` is a generic call; `f<T> (x)` is not; a space before `<` does not matter (`f <T>(x)` is a generic call). So `(a < b, c > (d))` is two comparisons, while `(a < b, c>(d))` is a one-element tuple holding the generic call `a<b, c>(d)`. `a < b > (c)` alone is rejected as chained comparison (E0002).

### 2.3 Expression orientation
Blocks, `if`, `match`, and `loop` (via `break value`) are expressions. `if` without `else` has type `void`. `fn f() T = expr` is shorthand for `fn f() T { expr }`. `return`, `break`, `continue`, and `panic(...)` have type `never`, which coerces to any type. Where `never` is expected, including inside a type such as `fn() never` or `E!never`, the expression must be shown to diverge on every path, and a `match` counts only if its arms also cover every value; otherwise it is E0401. `break` and `continue` act on the innermost loop whose body they are in: the condition of `while` and the value of `while let` and `for` are part of the loop around that loop. A lambda, a default value, a constant, a `test` block and a `defer` body (§8.5) are not part of a loop around them. A `break` or `continue` without a loop is E0809. Assignment is a statement, not an expression: `x = y` has no value and cannot appear where an expression is required (E0004); use a block, as in `=> { n += by }`.

### 2.4 Evaluation order
Left to right, always: the callee, then arguments in **source order** (named arguments included), then omitted defaults in parameter order; binary operands left then right (`&&`, `||`, `catch` short-circuit); struct literal fields in source order (the `...old` spread last); `list[i()] += f()` evaluates the place (`list`, `i()`) once, then `f()`. At scope exit, `defer`s and drops interleave in reverse order of registration/declaration (§7.5).

```
let label = if n > 0 { "pos" } else { "non-pos" }
fn square(x: i64) i64 = x * x
let first = loop {
    let v = next()
    if v > 10 { break v }
}
```

---

## 3. Bindings and functions [M1]

- `let` binds immutably; `var` binds mutably. Re-assigning a `let` is E0301. Shadowing with a new `let` in an inner or same block is allowed.
- Every binding must be initialized at declaration.
- Function parameters are immutable bindings unless declared `var x: T` (the callee then owns a mutable copy/moved value).
- Named and default arguments: any parameter may be passed by name; positional arguments must precede named ones (E0303); parameters with defaults may be omitted. Defaults are evaluated at each call. Passing more arguments than parameters, or leaving a parameter without a default unfilled, is E0309. A name that is not a parameter is E0308; a parameter passed twice (positionally and by name, or by name twice) is E0310.
- No function overloading: one name per scope (E0302).
- Every name must resolve to a local binding, a parameter, an item, an import, a generic parameter or a built-in; an unknown name or type name is E0308 (the fix suggests a close name in scope). Type names are checked wherever a type is written, type arguments included. The built-in traits (§6.5) and `Sendable` are known where a trait is named: a bound, `dyn`, or `impl Trait for Type`. Unknown members of std modules other than `std.fs`, `std.io`, `std.env` and `std.time` are not reported yet.
- Types declared inside a body are not typed yet. Name checking recognizes a body-local struct in type arguments to `List`, `Set`, `Map` and generic structs. A direct annotation such as `let x: Local = ...` or an annotation using a generic enum such as `let o: Option<Local> = None` can report E0308.
- A default value must have its parameter's type (E0401). It is evaluated at the call site, before the callee runs, so it may use items but not the other parameters (E0308). It must be constant or pure: `return` and `try` in a default are E0809, as is a `break` or `continue` without a loop (§2.3), and it may not use capabilities or other effects: a value holding a capability in a default is E0307 (a lambda in a default is its own function and may use what it is passed); other effects in a default are not checked yet.
- Lambdas: `x => expr`, `(a, b) => expr`, `(x: i32) => { ... }`, `() => expr`. There is no implicit `it` parameter, no trailing-lambda call syntax, and no `|x| expr` form (E0001).
- A lambda is its own function. Where a function type `fn(A) R` is expected (an argument, an annotated `let`, a return value), a parameter without a type takes its type from `A` and the body must produce `R`; a parameter with a type must match `A` exactly, and the number of parameters must match. A wrong parameter count is a type mismatch (E0401), not a call arity error (E0309). Without an expected type, every parameter must be annotated (E0401, with a fix that adds placeholder annotations), the values the lambda returns, the body's last value included, must have one type, which is its result (E0401: `1` and `Some(1)` do not, a `T` and an `E!T` do), and `try` in the body is E0401 because the lambda's error set is not known; give the binding a `fn` type. A lambda passed directly to a resolved standard adapter takes its parameter types from the checked receiver and the supported call signature (§4.8). A direct argument to a method without a resolved callback signature may still omit parameter annotations. Those parameters remain unknown unless the receiver supplies checked element evidence. Inside the body, `return`, `try` (E0803, E0804) and `errdefer` (E0808, and the type of `errdefer |e|`) refer to the lambda's return type, not the enclosing function's, and a discarded error union is E0807 as anywhere else.
- Function values: named functions and non-capturing lambdas have type `fn(A) R`. Capturing lambdas are described in §7.6. A named function used as a value has every parameter in its type, defaulted ones included. Function types match when their parameter types are identical and the result coerces (`never` into any type); anything else is E0401. A function value is called positionally: its type has no parameter names or defaults, so a named argument is E0308 and every argument is required (E0309). Calling a value that is not a function is E0401.
- A block-bodied function without a return type returns `void` (`fn log(s: &str) { ... }`).

```
fn greet(name: &str, greeting: &str = "Hello") String = "${greeting}, ${name}"
greet("Ada")                       // ✓ "Hello, Ada"
greet("Ada", greeting: "Hi")       // ✓
greet(greeting: "Hi", "Ada")       // ✗ E0303 positional after named
```

### 3.1 Effects [M2]
A signature states every effect of its function. Effects are `io`, `panic` and `diverge`:
- `io` is carried by capabilities (§10): a function can do I/O, spawn, send or read the clock or entropy only through a capability it receives as a parameter, a capture, or a field of one. There is no other source of I/O, so the parameter list is the `io` declaration.
- `panic`: may panic (§11), including `!` unwraps, overflow, bounds and division traps.
- `diverge`: may fail to return (`loop`, `while`, recursion, blocking `recv`).

A plain `fn` may have all three. A `pure fn` has none unless it lists them in `effects(...)`: `pure fn clamp(x: i32) i32` must not panic or diverge, while `pure fn mean(xs: &[]f64) f64 effects(panic)` may panic. The compiler checks purity; it never trusts it:
- a `pure fn` takes, captures and constructs no capability, `Pid`, `Inbox` or native-code value, directly or inside any struct field, enum payload, tuple, collection, generic argument or `dyn` value (E0304); a generic `pure fn` may not be instantiated with such a type (E0304 at the instantiation). Two exemptions only: the bodies generated by the std derive functions for `Clone`, `Eq`, `Hash` and `Debug` (§14; code from user comptime generators is checked like hand-written code) may copy a capability, `Pid` or `Inbox` field, compare and hash it by identity and print its kind, never invoke, narrow or build one; and `migrate` may move such values opaquely (§12.5). Hand-written pure impls stay under E0304, and a `dyn Trait` call in a pure body is allowed only when the trait method is declared `pure`;
- a named function or lambda coerces to a `pure fn(...)` type only if it meets these rules itself, captures included (E0307); trait methods declared `pure` (in std: `Eq`, `Ord`, `Hash`, `Clone`, `Debug` formatting and the arithmetic operator traits) must be implemented by `pure fn`s with no more effects (E0307);
- it may call only `pure fn`s (or `pure fn(...)`-typed parameters) whose effects are a subset of its own, so a pure function cannot call an effectful one (E0305);
- without `panic` it uses no `!` unwrap, `panic`/`todo`/`assert`, indexing, `/`, `%`, trapping arithmetic, trapping `as` conversion (int→int, float→int, refined) or shift by a non-constant or out-of-range amount: use wrapping or checked forms and `.get(i)` (E0306); without `diverge` it uses no `loop`, `while` or recursion, only `for` over finite iterators (E0306).

Pure functions are deterministic: same arguments, same result. `comptime` code (§14) may call only `pure` functions, with `panic` and `diverge` allowed there (a panic is a compile error and the step limit bounds divergence); contracts (§17) may call only `pure` functions. A public function's effect set is part of its API (§19, `mobius publish`).
```
pure fn area(s: &Shape) f64 = match s { Circle(r) => PI * r * r, Rect(w, h) => w * h }   // ✓ float ops never trap
pure fn load(fs: Fs) String = ...      // ✗ E0304 pure fn takes a capability
pure fn half(x: i32) i32 = x / 2       // ✗ E0306 `/` may panic: declare effects(panic) or use x >> 1
```

---

## 4. Types [M1 unless noted]

### 4.1 Primitive types
| Type | Notes |
|---|---|
| `i8 i16 i32 i64 i128` `u8 u16 u32 u64 u128` | fixed-width integers |
| `int` | alias for `i64` |
| `isize usize` | pointer-sized |
| `f32 f64` | IEEE-754 |
| `bool` | `true`/`false` |
| `char` | Unicode scalar value (4 bytes) |
| `void` | unit type `()`, one value |
| `never` | no values; type of diverging expressions |

Lengths, indices and positions are `i64`: a length, an index or a position indexes a list, array or slice, and slices these and a string, without a cast. The checker types the `len` and `count` of lists, maps and strings; those of a set keep the existing fallback.

### 4.2 Numeric rules
- No implicit conversions, including widening. Numeric conversions use `x as T`: int→int traps if the value does not fit; float→int traps on NaN/out of range; int→float rounds to nearest. The same syntax marks the boundaries of integer-backed distinct types (§4.7). `as` accepts no other conversion: it is E0401 to convert to or from a reference, struct, enum, tuple, collection, string or type parameter. A reference to a number is read as the number, and `bool` and `char` convert only to themselves. Lossless checked helpers: `T.from(x)` (compile-time-proven lossless) and `T.tryFrom(x) Option<T>`.
- `+ - * /` and unary `-` trap on overflow **in all build modes** (debug and release); no build mode, flag or attribute disables overflow or bounds checks; this includes `MIN / -1`, `MIN % -1`, and `MIN.abs()`. Integer division or `%` by zero traps. A trap is a panic (§11).
- Integer `/` truncates toward zero; `a % b` has the sign of `a` (`-7 / 2 == -3`, `-7 % 2 == -1`).
- Floats follow IEEE-754: `1.0 / 0.0` is `inf`, `0.0 / 0.0` is NaN; float ops never trap.
- The checker recognizes default `f64` literals and written `f64` types, including enum payload bindings. For an inferred `match` result, agreeing `f64` arms yield `f64`, whatever the scrutinee. An unknown arm leaves the result unknown. Native floating-point lowering remains outside M1 (§19).
- Wrapping operators: `+% -% *%`. Saturating and checked variants are std functions: `a.saturatingAdd(b)`, `a.checkedAdd(b) Option<T>`.
- Shifts: the shift amount has the left operand's type; an amount that is negative or ≥ bit width traps. `>>` on signed integers is arithmetic (sign-extending), on unsigned it is logical.
- Comparisons require identical types.
- Unary `-` on an unsigned type is E0401.

```
let a: i32 = 5
let b: i64 = a           // ✗ E0401 mismatched types: expected i64, found i32 (fix: `a as i64`)
let c: i64 = a as i64    // ✓
let d: u8 = 255 +% 1     // ✓ 0
```

### 4.3 Strings [M1]
- Type names resolve in the module where they are written. A declared struct or enum named `String` shadows std `String` in that module; it remains a distinct type. In another module without that shadow, an annotation `String` still means std `String`: assigning a value of the declared type to it is E0401, and its qualified name (such as `a.String`) must be used instead.
- `String`: owned, growable, UTF-8. `&str`: borrowed UTF-8 slice. String literals without templates have type `&str` (static); template literals have type `String` (§1.5).
- Borrow conversion: `&String` coerces to `&str` wherever `&str` is expected. At call sites the `&` is explicit: `greet(&name)` with `name: String`; passing `name` is E0712. A returned place is borrowed by the result type (`fn name(self: &User) &str = self.name`, §7.3).
- Byte-range slicing `s[a..b]` yields `&str` and traps on endpoints that fall between character boundaries. On a resolved standard `String` or `&str`, zero-argument `s.len()` returns the byte length as an owned `i64` in both the checker and native lowering (§19).
- Iteration: `for c in s.chars()` (chars), `s.bytes()` (u8). `s[i]` is E0402 (no char indexing; fix suggests `s.chars().nth(i)` or `s.bytes()[i]`).
- For a resolved standard string, zero-argument `bytes()` gives a single-name `for` binding the type `u8`, `chars()` gives `char`, and `lines()` and `splitWhitespace()` give `&str`. This applies to direct calls and to unannotated single-name immutable locals and aliases of those locals. Grouping the call, receiver, or alias preserves inference, as does using a resolved shared `String` receiver. Rebindable locals, unresolved receivers, unsupported argument forms, and other indirect iterators keep the existing checker fallback.
- The `for` iterable is checked in the enclosing scope. Its names resolve before the loop's item binding or any binding in the body comes into scope.
- These iterators borrow the receiver through the loop (§7.4). Bytes and characters are owned copies. Items from `lines()` and `splitWhitespace()` are views of the source string and keep it borrowed while live. String iteration and `char` are outside the M1 native subset (§19).
- On a resolved standard `String` or `&str` receiver, `split(separator)` takes one positional `&str` and yields `Iter<&str>`. Pass a string literal or view directly, and use `s.split(&sep)` when `sep` is an owned `String`. The existing `&String` to `&str` coercion applies. An owned `String` passed by value or a `char` separator gives E0401. Unresolved inputs and other argument forms retain checker fallback.
- The `split` iterator borrows both the receiver and separator through its last use, including use through an alias or a live adapter. A loop holds both loans through iteration. A yielded view borrows only the receiver, even when the separator aliases that receiver. Borrows captured by a checked `filter` predicate last through the filtered iterator’s last use. The checker infers those views in direct loops and through inferred immutable iterator locals and aliases, including supported `filter` results. The return rules in §7.3 also apply to a returned `split` iterator. M1 supports `split` in the checker only (§19).
- Zero-argument `toString()` on a resolved standard string, integer, or boolean produces an owned `String`. Native lowering supports the string and boolean forms and integers supported by the backend (§19). Other receiver types and argument forms keep the existing checker fallback.
- On a resolved standard string receiver, `startsWith(pattern)` and `endsWith(pattern)` check for a prefix or suffix and infer an owned `bool` for a single positional `&str` pattern. This includes checked `&mut String` parameters and aliases. A checked call reads its receiver and the result carries no receiver loan. This includes a resolved `&String` pattern through the coercion above. Unresolved receivers or patterns and other argument forms keep the existing checker fallback. A `char` pattern is E0401. Both predicates are checker-only in M1 (§19).
- Zero-argument `toUpper()` and `toLower()` on resolved standard string receivers produce owned `String` values. Unresolved receivers and other argument forms keep the existing checker fallback. M1 supports these conversions in the checker only (§19).
- Zero-argument `trim()` on a resolved standard string receiver produces an `&str` view with leading and trailing whitespace removed. The view keeps the receiver borrowed while it is live (§7.4). Unresolved receivers and other argument forms keep the existing checker fallback. M1 supports `trim()` in the checker only (§19).
- Zero-argument `asStr()` on a resolved standard `String` produces an `&str` view of the full string. The view keeps the receiver borrowed while it is live (§7.4). The zero-argument checks for `asStr()`, `trim()`, `len()`, `isEmpty()`, `toString()`, `toUpper()` and `toLower()` also use the pointee of a written non-rebindable `&mut String` parameter or an immutable binding with a checked String reference. The view methods reborrow the source through last use. Stable aliases of checked exclusive String references follow the reborrow rules in §4.8. Owned and scalar results carry no receiver loan. Other unresolved receivers and argument forms keep the existing checker fallback. M1 supports `asStr()` in the checker only (§19).
- For a resolved standard `String`, unannotated immutable bindings such as `let r = &s` and `let alias = r` retain the shared pointee type. The checker uses that type for supported receiver methods and when coercing a shared pattern in `startsWith` or `endsWith`, including grouped receivers and patterns such as `(alias).len()` and `s.startsWith((alias))`. Rebindable and unresolved aliases keep the existing fallback. Native lowering supports `len()` through these aliases. `asStr()`, `startsWith()`, and `endsWith()` remain checker-only (§19).
- A grouped inline shared borrow such as `(&s).len()` retains the resolved standard `String` receiver for the same methods. Mutable borrows and unresolved receivers keep the existing fallback. Native lowering supports `len()` on this form (§19).
- `str` in a type position is an alias for `&str`, so a struct field typed `str` is a borrow field (E0703); use `String` for owned fields (`&str` is canonical; `str` is only an alias). A shared reference to either is `&str` itself, whether it is written out or comes from an alias or a type argument; `&mut str` stays an exclusive borrow.
- Concatenation uses templates or `String.push(&str)`; `+` is not defined on strings.

### 4.4 Composite types
- Tuples `(A, B)`; access `t.0`, `t.1`.
- Fixed arrays `[N]T`, `N` comptime-known. Value type; copies if `T` copies.
- Slices `[]T`: a borrowed view (pointer + length) into an array, list, or string bytes. `[]T` is a borrow type and follows §7 rules; `[]mut T` does not exist—use `&mut List<T>` or `&mut [N]T`.
- `List<T>`, `Map<K, V>`, `Set<T>`: owned std collections. Literal `[1, 2, 3]` has type `List<T>` unless the expected type is `[N]T`.
- Indexing `xs[i]` traps when out of bounds, which a negative `i` always is; `xs.get(i)` returns `Option<&T>` (§9). The index of a list, slice or array must be an integer or a range, and that of a map a key (E0401).
- What `push` and `insert` store in a list, map or set must have its element, key or value type (E0401), as must what `xs[i] = v` and `m[k] = v` store.
- Assigning to a list element (`xs[i] = value`) requires mutable access. A list owned by a binding declared with `let` cannot be updated through that binding (E0301).

In M1 the std collection types, `Option<T>` and error unions are compiler-provided generics; user-defined generics arrive in M2.

### 4.5 Structs
```
struct User {
    name: String
    email: Option<String>
    age: i32 = 0          // default used when omitted in a literal
}
let u = User { name: "Ada".toString(), email: None }
let older = User { age: 40, ...u }        // spread: remaining fields moved from u; u is consumed
let { name, .. } = older                  // moves `name` out; `older` is partially moved
let { name: n2, email, age } = User.new("Bo".toString())   // all fields named: no `..`
```
There are no implicit coercions besides `never`: a missing field value is written `None` and a present one `Some(x)` (§9).
- A literal gives each field at most once (E0310) and every field without a default unless a `...old` spread supplies the rest (E0404); a struct declares each field name once, and a method in its `impl` may not share a field's name, since `s.f(x)` could mean either (E0302); a field name the struct does not declare, in a literal or in `x.f`, is E0308 (the fix suggests a close field name). Assigning to a field (`u.age = 41`) requires the binding that owns the struct to be `var` (E0301).
- Fields are private to the module unless `pub`.
- Structs, enums and error sets must have a finite inline layout. A declaration that contains itself by value, directly or through other fields or payloads, is E0313. Tuples, `Option` and error unions store their components by value. A recursive field or payload can use an owned collection such as `List<Node>` to store its children. References, slices and function signatures do not embed the types they name. The storage restrictions in §7.2 still apply.
- `@json("name")` before a struct field sets its JSON key for `@derive(Json)` (§18 `std.json`), so outside names that are keywords still map: `@json("type") kind: String`. Other derives ignore it; on a field whose type has its own derive, `@json` sets only the key under which the outer struct writes that field, and the field's value is encoded by its own type's derive. Keys are compared as exact decoded strings: case-sensitive, after JSON unescaping, with no Unicode normalisation; this applies both to uniqueness and to matching input keys when decoding. Rules, each violation E0418 (**[Later]**: the checker does not emit E0418 yet):
  - the argument is exactly one non-empty string literal (no template, no comptime expression); `@json` appears at most once per field;
  - keys are unique after renaming across all fields, renamed or not: `@json("isAdmin") note: String` beside `isAdmin: bool` is an error, so input can never write one field through another's name (mass assignment);
  - `@json` on a struct without `@derive(Json)` is an error, and an unknown field attribute is an error, never silently ignored; enum cases and payload fields take no attributes (E0001), and a derived enum uses its case and payload field names;
  - `@derive(Json)` on a type with a capability, `Pid` or `Inbox` field, directly or nested, is an error.
  
  `@json` changes only the key: visibility and type checks are unchanged, and a `Secret` field is E0414 under any key. Derived JSON covers every field, private ones included (deriving is the module's opt-in): `@derive(Json)` serialises private fields too, so data that must not go out belongs in a `Secret` (E0414 under any serialiser). Decoding rejects unknown and duplicate keys. The serialiser escapes keys like any JSON string.
- `data struct` is sugar: it auto-derives `Debug, Eq, Hash, Clone` (**[M3]** with derive; in M1 `data` is accepted and derives `Eq` and `Debug` built in).

### 4.6 Enums
```
enum Shape { Circle(r: f64), Rect(w: f64, h: f64), Empty }
let s = Shape.Circle(r: 1.0)     // or Circle(1.0) when the expected type is Shape
```
Cases are referenced as `Shape.Circle` or, when the expected type is known (patterns, arguments, `let s: Shape = ...`), unqualified `Circle`. Enums are tagged unions; payload fields are named and may be passed positionally. A case is a value of its enum, so `let n: i64 = Shape.Empty` is E0401, also when the case is imported, belongs to a generic enum or is named through an alias.
Their payloads follow the finite inline layout rule in §4.5.
For a non-generic enum, named directly or through an alias without type parameters, and for such an alias that gives a generic enum its type arguments, a direct call `Shape.Circle(...)` fills each payload field once (E0309), and the type of each argument is checked against its field (E0401). `Shape.Name` in an expression is E0308 when `Name` is neither a case of `Shape` nor a function that an `impl`, a trait or a built-in trait declares.

Enums may take type parameters [M1; generic structs and functions are M2]: `enum Pair<A, B> { Both(a: A, b: B), Neither }`. Each use names its arguments (`Pair<i64, bool>`); payload fields of a case take the substituted types, and `match` checks exhaustiveness over them like any enum. A constructed case gets its arguments from the expected type (a `let` type, a parameter, a return type) or, failing that, from its payload (`Some(1)` is an `Option<i64>`). A number there is an `i64` before the other fields are compared, so for `C(n: T, b: Box<T>)` and a `y: u8`, `C(1, Box { v: y })` is E0401; write `1 as u8`. A bare `None` with no expected type takes the type of its sibling: the other branch of an `if` or other arms of a `match` (`if b { Some(1) } else { None }` is an `Option<i64>`), the other operand of `==` (`o == None`), or the first typed element of a list literal (`[a, None]`). A case whose type arguments neither fixes is E0401: `let x = None` with no expected type, `1 + None`, `None == None`, or `One(1)` for `enum P<A, B> { Both(a: A, b: B), One(a: A) }`. A literal of a generic struct gets its arguments from those written (`Box<i64> { v: 1 }`), from the expected type or from the values of its fields (`Box { v: 'c' }` is a `Box<char>`), and each field is checked against the type that they give it (E0401). Where several values give one argument, it is the type that all the others fit, as `u8` fits `E!u8`; error sets are not joined, so an `A!u8` beside a `B!u8` is E0401 unless the arguments are written. A reference is compared as what it points to, and the argument is taken from the values that are not references, even where a reference has the wider type: a `u8` beside a `&(A!u8)` is E0401. Where all the values for an argument are references, the literal has no type, but they are still compared with one another. When the arguments come from the fields and one of these fields is written with a number or never returns, or the literal has `...old`, the literal is not checked yet: neither its fields against one another nor the literal against its place; write the arguments, `Box<i64> { v: 1 }`. A use with the wrong number of type arguments (`Option<i64, bool>`) is E0309. The same applies to generic structs, to `List`, `Set` (one each) and `Map` (two), and to type arguments on a struct, enum, distinct type, alias or primitive that takes none (`i64<bool>`). A type that needs too many instances (a case that grows its own type arguments) is E0311, as is a generic struct whose fields name generic structs more than 32 deep. The latter is reported where the struct is named with type arguments in a signature, a `let` type, a field of a non-generic struct or an enum case (of a generic enum too), whether or not that declaration is used; the fields of a generic struct and an unused type alias do not report it. A tuple with more than 1,024 slots, those of the tuples in it included, is E0311 too. A tuple type is reported where it is written, also when no value has it; one in a type alias is reported where the alias is used. A case pattern matched against a value that is not that enum, such as `Some(None)` on an `Option<i64>`, is E0501.

### 4.7 Type aliases
`type UserId = u64` is a transparent alias: a type annotation or cast that names an alias is checked as the alias's target, with type arguments in place of its parameters. Struct literals, enum and error-set cases and case patterns may name the target through an alias; a generic alias whose target is one of its parameters, heading a struct literal, builds the expected struct. An alias takes exactly as many type arguments as it declares (E0309). An alias that reaches itself, directly or through other aliases, is E0314; declare a struct or enum for a recursive type. A written type whose aliases expand to more than 8,192 parts, 128 levels or 128 nested aliases, or take more than 65,536 steps to expand, is E0312.

A module can declare an integer-backed distinct type. The declaration has its own type identity, including when two modules declare the same name with the same representation. The ordinary visibility and import rules apply (§15). `distinct` is contextual at the start of a module item and remains available as an identifier elsewhere.

```
pub distinct UserId = u64
distinct OrderId = u64

fn roundTrip(id: UserId) UserId = id
fn rawId(raw: u64) u64 = roundTrip(raw as UserId) as u64
```

The representation is a built-in integer type of at most 64 bits. `raw as UserId` requires the exact backing type or an integer literal that fits it. `id as u64` explicitly extracts that representation. A cast between two distinct types or between a distinct type and a different integer type is E0401. Assignments, arguments and returns require the declared type. Extract the integer before using operators or integer formatting. Distinct types are copy types and have the same native layout as their backing integers. Generics on distinct declarations and operator definitions for them are outside this slice. In a package, `mobius query type-at` displays the package, declaring module and distinct type name.

### 4.8 Type inference
Resolved local bindings retain their type through supported typed method results, including `Map.values`, mapped lambda results, and `Option` payloads from list/map `get` and `getMut`. Unsupported methods still yield unknown types. Receiver identity for a resolved local comes from that type rather than a separate binding hint. Constructs still outside the typed subset retain the conservative unknown-receiver checks.

A single-name `let` or `var` initialized from a checked exclusive String parameter or alias reborrows its source through last use. An inferred binding or a written `&mut String` retains exclusive access. A written `&String` or `&str` takes a shared reborrow, allowing reads through its parent while the alias is live. Stable aliases also retain checked String or str receiver identity. Receiver calls borrow for the duration of the call, and a resulting view keeps its source borrowed through the view's last use. Moving the reference into a tuple still consumes it.

A mutable String reference holder can infer its pointee and access from a direct borrow of an owned local String. A whole-binding assignment to a tracked holder reborrows a compatible checked reference or uses the loan of a direct borrow of an owned local String. A live alias of the previous value keeps its previous source borrowed. After control flow joins, a holder can retain loans from more than one possible source. Checked tails of conditional right-hand sides retain their loans, and other tails use the existing conservative source checks. A call with a compatible reference result replaces the holder and retains the loans carried by the call. For an opaque call with a compatible reference result, chains of local aliases retain the result’s access and reborrow the previous alias through last use. Each parent can be used again after its child’s last use. The chain retains the call’s loans and ordinary String method-call behavior for both local and parameter initializers. Result declaration checks still use the existing fallback when the source remains unresolved.

For a call on a resolved standard `Map` or prelude `Option`, any receiver identity inferred from its result comes from the checked result type. If the checker leaves that call's result unknown, it applies the unknown-receiver checks to uses of the result.

A zero-argument call to a visible, non-generic inherent `clone` on a resolved non-generic struct uses its written result type when that type resolves. `Self` in the result type names the struct of the impl, and a grouped inline shared borrow such as `(&p).clone()` uses the method of the borrowed struct. If the checker recognizes an explicit struct method but cannot type the call this way, the rule for other methods below applies. The checker also infers the struct type for zero-argument implicit `clone` calls on a grouped shared parameter `(p).clone()` or inline shared borrow `(&p).clone()` when the borrowed struct resolves (§7.1).

For other inherent methods, a zero-argument call on a resolved non-generic struct uses the visible method's written result type when the checker can represent it. The method must be non-generic and take only `self`, by value or shared reference. Shared methods, including a declared shared `clone`, also resolve on supported shared receivers. These include `&P` parameters, grouped inline borrows, and immutable aliases of checked shared borrows or checked shared method results. A method call through a checked borrowed struct projection uses the visible field's declaration and the projection's borrow access. The result is resolved in the declaring module, including `Self`, and subsequent bindings and member lookups use that result type. A by-value call on an owned receiver consumes it under §7.1. A shared call reads the receiver and a borrow-carrying result retains its loan under §7.3–§7.4. A call of any other method declared once for its type (inherent, on a generic struct or enum, or from a trait `impl`), with or without arguments, has the written result type with the receiver's type arguments filled in. A value of that type is compared like any other (E0401): with `fn view(self: &Self, k: i64) &str`, `let s: String = p.view(1)` is an error. An associated function has no receiver to fill them from, so `Box.of(1)` has no type when its result is a `Box<T>`, and neither has a call whose result names a type parameter of the method itself or one with a spread argument.

When the checker resolves an implicit `clone`, the call takes zero arguments and produces the receiver type, or the pointee type for a supported shared receiver. Positional, named, and spread arguments give E0309 on this path. Unsupported receiver and call forms retain the existing fallback, including grouped shared struct receivers with arguments. The M1 checker infers the result of an implicit clone without proving a `Clone` implementation.

Grouping parentheses around an inline method callback preserve its contextual parameter and result typing. Argument names, spreads, and additional arguments still follow the method's existing checks.

A callback of a list method gets a borrow `&T` of each item, and an item of a Copy type (§4.9) as a copy, as `first()` and `get(i)` give one. So `names.map(x => x)` on a `List<String>` is a list of borrows and no `List<String>` (E0401), and a function passed as such a callback takes `&String`, not `String` (E0401). The checker reports these for items such as strings and structs, where it resolves both the item type and the call; other calls keep the existing fallback. A callback of a standard method may keep the item that it gets. In the signatures below, `I` is what the callback gets: `&T` or a copy on a list, and the item on a typed iterator.

A resolved standard list or iterator `fold` uses the seed type for both the accumulator and the call result. When the seed and element types are known, the expected callback type is `fn(Accumulator, I) Accumulator`. The checker uses this signature for inline lambdas and function values. E0401 reports a known incompatible callback type or result annotation. The same slot checks apply to two positional arguments, a positional seed followed by `callback:`, and `init:` and `callback:` in either named order. Literal empty-list spreads contribute no arguments. Invalid labels, duplicate slots, and opaque or nonempty spreads retain the unresolved fallback. On a resolved standard list, this fallback uses the type of the first explicit argument for the call result. When the element type is known, a two-parameter inline lambda in the second explicit argument also checks its return against that type. The fallback supplies no callback parameter types or accumulator loan evidence.

On a resolved standard `List`, an expected prelude `Option<T>` can type a bare `None` initializer in `fold(None, (acc, item) => ...)`. This applies to supported argument forms with a two-parameter inline lambda. The typed initializer supplies the accumulator and callback result types as usual. Without an expected option type, use an explicitly typed initializer. A non-template string literal seed gives an `&str` accumulator. A template literal seed gives an owned `String` accumulator. For a `String` accumulator, use an owned seed such as `"".toString()` and a template for concatenation (§4.3). A fold with resolved argument slots returning a known `&str` view, including a view wrapped in prelude options, keeps the loans of the receiver and arguments through the result's last use. Owned results end those loans at the call when the inputs have no later uses. List `fold` remains outside native lowering (§19).

An unannotated `let r = &collection` retains the resolved list or map type for method calls through `r`. Immutable aliases such as `let alias = r` retain the same pointee type. A supported method uses it to infer its lambda parameter types and result, so `alias.find(p => ...)` on a borrowed list of `P` yields `Option<P>`. Rebindable locals and unresolved pointees continue to use the existing receiver checks.

Zero-argument `first()` and `last()` and a single positional integer index to `get(i)` or `getMut(i)` supply a checked prelude `Option` payload on a parameter written as a standard `&mut List<T>`. The parameter may be declared `var` if it is never rebound. An immutable alias retains the same receiver and source. A plain prelude `Some(item)` in `match`, `if let` or `while let`, and both `!` and `.unwrap()`, use the element declaration. The shared lookups `first`, `last` and `get` copy checked integer, Boolean, character, floating-point and distinct scalar payloads. Those copies carry no source loan. A non-copy payload cannot be moved out of the list and retains the source loan through its last use, including accesses through checked aliases. `getMut` requires exclusive access and retains an exclusive loan, including for scalars. Checked exclusive iterator payloads retain exclusive access.

On a resolved written standard `Set<T>`, `&Set<T>` or `&mut Set<T>`, zero-argument `first()` and `last()` supply a checked prelude `Option` payload. An immutable alias retains that element and receiver evidence. The lookup is shared, including through an exclusive Set reference. A non-copy payload retains the source loan through its last use and cannot be moved or mutably borrowed. A checked integer, Boolean, character, floating-point or distinct scalar payload copies and carries no lookup loan.

On a resolved standard `Map<K, V>`, `get(k)` and `getMut(k)` supply a checked prelude `Option` payload when exactly one positional argument has a known type that fits `K`. Integer literal keys must fit the key width. A stable written map reference and its immutable aliases retain the map declaration and source. A written local map reference can also supply the declaration after straight-line rebinding when its initializer and each rebind directly borrow an already-resolved whole owned map of the same type and access. The lookup uses the current source loan. Branch-dependent rebindings and unproved sources retain the existing fallback. `get` copies proven scalar values and otherwise supplies a shared view. `getMut` requires exclusive receiver access and supplies an exclusive view, including for scalars. Both view forms retain the receiver loan through the last use of the payload extracted by `Some`, `!`, or `.unwrap()`. Wrong or unresolved keys and unsupported call forms use the unresolved payload checks.

An unresolved scrutinee gives a simple `Some` binding no receiver identity from the pattern spelling or a method name. For example, `first(0)` on a standard list or Set leaves the payload unresolved. A member read can give E1505 when a package declaration hides that name, even if the intended element type exposes it. A shadowed `Option` uses its own case declarations when the scrutinee resolves to that enum.

Postfix `!` and zero-argument `.unwrap()` use the checked prelude `Option` payload or a checked standard iterator payload. Owned payloads use their resolved type. Checked reference payloads keep their declaration, access mode, and source loans through aliases and member chains. A package enum named `Option` has its own cases and cannot use the prelude postfix unwrap. The receiver of either unwrap form stays unresolved when the checker lacks payload evidence.

By-value uses can read a proven copy scalar through an exclusive reference. This includes typed bindings and function results, generic value arguments, and `print` arguments from a checked `getMut` payload. The read uses the exclusive loan, so a conflicting operation before the read still reports E0708. The copied value carries no loan.

A typed or inferred reference alias of a checked exclusive payload view reborrows the parent. This applies to scalar and non-copy payloads, including borrowed slots from checked list and map lookups. Access through the parent or a second overlapping exclusive reborrow is E0708 while the child is live. Nested reborrows carry the restrictions of their ancestors through last use. A direct reference argument reborrows for the call.

A single-name `var` parameter written as a standard shared `&List<T>` can retain its pointee for method resolution. This applies to lists of known integer, Boolean, character, string, or in-scope type parameters, including nested standard lists. The parameter has no default and either is never rebound or every rebind is a plain assignment in the function’s outer block from an unshadowed immutable parameter with the same supported written type and no default. An exclusive borrow of either binding, nested writes, opaque or local sources, and unproved shapes retain fallback. This proof applies only to method receivers.

A plain assignment to a single-name `var` parameter or local declared as `&List<T>` checks the right-hand side's known reference mode and element type identity. It distinguishes written list, slice and array types inside nested lists, resolved prelude `Option` payloads, `Map` keys and values, and error-union success types. Array lengths are compared when both are integer literals. A reference assignment cannot coerce elements into an error union. The check can follow an exclusive reference through immutable aliases. The checker reports E0401 for known mismatches and retains its fallback when the right-hand side is opaque. The written type used for assignment checks is separate from receiver inference.

A `for` binding over a shared borrow of a resolved list uses the list's element type and retains a shared borrow of the source. This applies to shared list parameters, direct borrows such as `for n in &xs`, and immutable aliases of those borrows. Nested loops retain inner list types. Written-type hints still support iterables without a resolved element type, such as `Set<T>` and `Iter<T>`.

Indexing a shared borrow of a resolved list with a known integer type also retains the list's element type, including through immutable aliases and nested indexing. Copy elements can be read by value. Non-copy elements still cannot be moved out by indexing (§7.1).

Local tuple and struct patterns use the checked types of their slots and fields for their bindings, including renamed fields and nested patterns. The initializer is resolved before the new bindings enter scope, and an immutable alias can retain the resolved receiver. Reading a tuple slot such as `p.1` by value through a shared or exclusive borrow requires evidence that the slot copies. The same rule applies to each binding when a local pattern destructures a borrowed tuple or struct, including tuple and struct fields reached through nested projections such as `w.v.t` and `w.v.u`. The checker uses each visible field’s declared type along paths rooted in checked shared or exclusive parameters, their immutable aliases, and borrowed `self`. Wildcards and `..` ignore the corresponding values without moving them. Attempting to bind a value by move through a borrow is E0702.

A struct field binding in a `for` pattern binds by value, including in nested struct and tuple patterns. With a resolved borrowed item, binding a copy field copies it, and binding a non-copy field reports E0702 at the binding even if the loop body only reads it. This is an M1 compatibility change for borrowed loop patterns the checker previously accepted. For example, `for {name: s, ..} in users.iter() { print(s) }` reports E0702 when `name` is a `String`. To borrow the field, bind the whole item and write `let name = &user.name` inside the loop. Owned items can still supply fields by move. Wildcards and `..` leave fields unbound. A copied scalar carries no source loan. The loop retains the iterator’s loans through iteration.

Copy-field reads through an immutable, single-name shared struct parameter or a direct shared borrow use the resolved field type. Unannotated immutable bindings such as `let r = &value` and `let alias = r` retain the pointee for these reads and supported shared methods. Rebindable bindings and references without checked slot or pointee information can leave the pointee unresolved. Non-copy field values follow the borrow rules in §7.1–§7.4.

For a resolved prelude `Option` of a struct, a plain, unqualified `Some(item)` in a borrowed `match`, `if let` or `while let` binds a shared or exclusive view of the payload. The checker supports direct `&value` and `&mut value` scrutinees on an owned local, and reads or reborrows of immutable reference locals initialized by those direct borrows, including written reference locals. An immutable alias of a checked shared Option reference keeps that evidence. Written `&Option<T>` and `&mut Option<T>` parameters with an immutable single-name binding also supply this evidence when `T` resolves to an owned struct. A checked payload from a parameter keeps its reborrow of the parameter live through its last use. A conflicting write or overlapping exclusive reborrow through that parameter is rejected while the payload is live. A shared reborrow stays read-only even when it retains an exclusive source loan. The payload keeps its loans through the binding's last use (§7.4), including uses through aliases. Both `let alias = item` and `var alias = item` inherit the current borrow mode. A resolved direct function call with a written reference return type supplies that return mode while retaining its source loans. A call to a uniquely resolved, non-generic inherent or trait-impl method on a concrete struct supplies its written reference return mode when the arguments match the signature and the receiver supports the declared access. An exclusive method result requires an exclusive receiver parameter. For a resolved generic function or method with a concrete written mutable reference result, the checker can establish exclusive access from the single borrow-carrying parameter when its argument or receiver is proven exclusive. An argument bound directly to a type parameter still carries its loans. A checked shared payload view passed as such an argument keeps the result read-only even when another argument or the receiver is exclusive. An unconstrained type parameter `T` cannot satisfy a reference type. The checker reports E0401 when a generic body uses such a value to initialize a reference-typed binding, reassign a reference binding, pass a written reference parameter in a resolved direct or method call (including named arguments), or return a reference. For method arguments, the checker uses the method of the resolved receiver type, including shared and mutable references to concrete structs, immutable aliases of those references, and checked reference results in call chains. A generic receiver uses a method declared by exactly one of its resolved, non-generic trait bounds. Argument checks also use explicit borrows of field places with a resolved field type and sufficient access, and simple rebindable reference aliases whose initializer identifies the receiver and whose name has no assignments in the enclosing function. This evidence is used for argument expectations. Result and loan inference use the rules above. Methods with the same name on other types do not affect that choice. Calls with an unresolved receiver or several candidate methods retain the existing fallback. Written reference parameters are checked for both positional and named arguments, including calls that omit defaulted parameters and calls to generic methods. Reference expectations also apply to payloads of the prelude `Option`, such as `Some(x)` where `x: T` is passed to an `Option<&U>` parameter or used as part of an `Option<&U>` result. An actual reference of type `&T` or `&mut T` can satisfy a reference expectation. Other shared arguments bound directly to a type parameter can still permit the exclusive result. Each call in a method chain uses the preceding result’s pointee and access mode, and the result retains loans carried by the receiver and arguments. For ordinary value reads such as `let age = item.age`, the checker uses the payload declaration to check visibility and determine whether the field copies. Passing the borrowed payload as its owned struct type, binding it to that written owned type, or returning it as that type is E0702. A method call through a checked payload resolves each visible field in the receiver path, including nested fields such as `item.u.name`. A shared receiver reads the field through the payload loan, including prelude Option predicates such as `item.option.isSome()` and shared methods on enum fields. A reference returned by a checked method retains the receiver's loans. An exclusive receiver requires exclusive payload access (E0301 for a shared payload). Taking a non-copy field by value, including in a method call, is a move (E0702). Other uses as places keep the existing type fallback and are subject to the binding's access permissions. Qualified or nested patterns, rebindable reference holders, exclusive holder aliases and unresolved sources keep the existing fallback.

Zero-argument `isSome()` and `isNone()` read a checked prelude Option through owned or proved borrowed receivers. The result is an owned `bool` and carries no loan. Reading the predicate does not consume a payload.

An immutable, single-name function parameter written as prelude `Option<&T>` or `Option<&mut T>` can supply a checked payload when `T` resolves to a struct. The payload carries the reference supplied by the caller. A function can return that reference under the single borrow-carrying parameter rule (§7.3). A zero-argument `isSome()` or `isNone()` reads the holder and returns `bool`.

An immutable local initialized with the resolved prelude constructor `Some(&value)` or `Some(&mut value)` can supply a checked payload in `match opt`, `if let Some(item) = opt` or `while let Some(item) = opt`. Here `value` is a whole local of struct type `T`, and the plain, unqualified `Some(item)` pattern carries the original loan into the arm, success branch or loop body. An unannotated binding gets its payload access from the explicit borrow. Immutable aliases of these locals and parameters carry the same payload and loan into `match`, `if let` and `while let`, including through chains of aliases. For both locals and parameters, matching a shared payload leaves the holder available for another match, and matching an exclusive payload moves the holder. A written `Option<&T>` or `Option<&mut T>` supplies the access mode, so a written shared payload stays read-only even when its initializer borrowed the source exclusively. The payload and its immutable aliases use the struct declaration for member visibility and ordinary copy-field reads. An exclusive payload can modify the pointee while the Option binding itself stays immutable. Passing the bare Option holder to a reference parameter requires an explicit borrow (E0712). A reference extracted with `opt.unwrap()` or `opt!` keeps the payload access and loan, including through holder and payload aliases. A shared payload can be passed to a shared reference parameter. Passing it to a mutable reference parameter gives E0301.

A resolved direct call to a non-generic function written to return prelude `Option<&T>` or `Option<&mut T>` supplies the payload access when `T` resolves to a struct and the call supplies the single borrow-carrying argument (§7.3). Both `someRef(source)!` and `someRef(source).unwrap()` carry the source argument’s loans. A plain `Some(item)` in `match`, `if let` or `while let` can carry these loans when the scrutinee is the call itself or an immutable single-name binding or alias, and the checker can verify the source is live. When a match arm yields a checked reference payload, the result keeps its source loans and reference access. The checker combines the loans from all arms that can yield a value. These loans stay live through the last use of the payload, the match result, or an alias that carries them. A written shared annotation narrows the payload’s access while preserving the original loan. Rebindable Option holders, unresolved call shapes, temporary sources, and qualified or nested patterns retain the existing fallback. Matching a rebindable `var` Option holder by value moves it, including when its payload is a shared reference. On a reachable backedge, matching that same holder again without assigning a replacement can give E0701.

For these checked payload aliases, a plain reassignment uses the new value’s access at that program point. Access can be proven shared, unknown, or proven exclusive. At a join, a shared path makes the result shared, and an unknown path keeps the result unknown unless another path is shared. A written shared reference type stays read-only. When a call’s return mode is unresolved, shared evidence from its receiver, arguments, captures, or callable holder still restricts the result. Otherwise the existing access checks apply. Neither the access of the replaced value nor an exclusive loan alone proves exclusive access to the new value. The usual loan conflicts, expiry and last-use rules apply to loans carried by the result. This analysis checks reassignments within lambda bodies and uses shared return and capture evidence for stored lambdas. Direct calls to immutable local lambdas track captured tuple writes as described in §7.2.

Direct `self.field` reads inside a concrete inherent struct impl use the impl's struct for field types and visibility when the method takes that struct by value or shared reference. Grouping `self` preserves the field lookup. A non-copy field read through shared `self` follows the same borrow rules as other shared struct field reads. In a generic impl such as `impl<T> Box<T>`, a field of type `T` can be returned as `T` through an owned `self`, as `&T` through a shared `self`, or as `&mut T` through an exclusive `self`. An inferred immutable alias of `self` preserves the field type and access mode.

On a resolved list of `T` or its typed iterator, `min()` and `max()` yield `Option<T>`. The payload retains `T` through a local binding and unwrap, including when the iterator came from a shared alias.

On a list or typed iterator with a resolved element type `T`, `flatMap(f)` uses the result's element type when the single positional callback has type `fn(I) List<U>`. The checker can represent the resulting iterator as a list of `U`. A resolved standard iterator with a single positional inline callback keeps checked item evidence when its tail returns a resolved cursor yielding shared value items or a nonempty list literal of checked owned scalar, String, or struct values. A shared item retains its source loan through its last use, including when the inner cursor is named by an immutable callback-local alias. Owned items follow their copy or move rules. Exclusive inner cursors, unresolved callback results and unproved iterable shapes keep the existing fallback.

On the same receivers, `filterMap(f)` produces an iterator of `U` when the single positional callback has type `fn(I) Option<U>` and `Option` resolves to the prelude enum. The checker uses this argument form to infer an inline lambda's parameter type from the receiver. The iterator carries the receiver's and callback's loans. Unresolved callbacks and other argument forms keep the existing fallback.

On a resolved prelude `Option<T>`, `orElse(f)` retains `Option<T>` when the single positional callback takes no arguments and returns `Option<T>` or diverges. An inline callback gets `Option<T>` as its expected result, so `o.orElse(() => None)` takes its payload type from `o`. The result keeps the receiver's and callback's loans.

The zero-argument `isSome()` and `isNone()` predicates on a resolved prelude `Option<T>` produce an owned `bool`. This includes immutable single-name shared parameters such as `o: &Option<T>`, with or without parentheses around the receiver. User-defined predicates and calls with unresolved receiver types or unsupported argument forms keep the existing checks. The predicates are outside native lowering (§19); `match` and `if let` support native `Option<T>` handling.

Zero-argument `isEmpty()` on a resolved standard list, map, `String`, or `&str` produces an owned `bool`. Map and List calls use shared receiver access, including through checked exclusive parameters and their proved aliases. Collection inference also applies through shared collection aliases and to iterators the checker represents as lists, including the results of `iter()` and `intoIter()` and their inferred aliases. Unresolved receivers and unsupported argument forms keep the existing checks. The result carries no receiver loan. Native lowering currently supports string `isEmpty()` only (§19).

On a list or typed iterator with a resolved element type `T`, `any(f)` and `all(f)` produce an owned `bool` when the single positional callback takes `I` and returns `bool` or diverges. An inline callback is checked against `fn(I) bool`. Unresolved callbacks and unsupported argument forms keep the existing fallback.

Under the same receiver and callback conditions, `position(f)` produces an owned prelude `Option<i64>` with the zero-based index of the first matching element, or `None` when no element matches. A shadowed prelude `Option` keeps the existing fallback.

On a resolved standard `Map<K, V>`, zero-argument `keys()` and `values()` produce `List<K>` and `List<V>`, respectively, when the element type is known. They read the receiver and keep its source borrowed through the result’s last use, including through checked exclusive parameters and proved aliases or written rebindings. Unsupported argument forms and unresolved receivers or element types retain the existing checks. Returning a checked view of a function-local or temporary Map in a `List` result reports E0707. A view can reach the result through aliases, branches, generic identity, Option extraction, a checked borrowed element lookup, or a List item whose value is a view. A resolved standard List transformation does not carry the receiver's view identity simply because it borrows the input. A view actually stored in the result, such as one returned as an item by an inline mapping callback, keeps its provenance.

On a resolved standard `Map<K, V>`, `containsKey(k)` produces an owned `bool` when the single positional argument has type `K` after defaulting integer literals. A checked call reads the receiver and its result carries no receiver loan. Other argument forms and unresolved key types keep the existing checks. Map methods remain outside native lowering (§19).

A checked `Map.getMut(k)` requires exclusive receiver access. Its borrowed payload, including a tuple payload, carries the receiver loan through last use.

A lookup, `m[k]`, `get(k)`, `getMut(k)`, `containsKey(k)` or `remove(k)`, takes a key or a borrow of one, and a `&str` for a `String` key; `insert` stores the key and needs an owned one (`insert("k", v)` on a `Map<String, V>` is E0401).

On a resolved standard list of `T` or an iterator represented by that list type, `contains(value)` produces an owned `bool` when the single positional argument has type `T` after defaulting integer literals. A checked call reads the receiver and its result carries no receiver loan. Other receivers and unresolved or incompatible arguments keep the existing fallback. List and iterator methods remain outside native lowering (§19).

On a list or typed iterator with a resolved element type `T`, `reduce((a, b) => ...)` checks the single positional, two-parameter lambda as `fn(I, I) T`. A compatible inline or named callback with a checked return type gives the call a prelude `Option<T>` result. An empty collection yields `None`. Unresolved callbacks and receivers, other argument forms, and a shadowed prelude `Option` keep the existing fallback.

Local, bidirectional, within a function body (unification; no inference across function signatures). A nonempty list literal checks ordinary and deferred elements against its first known element type (E0401 on incompatible elements), then retains that type in an inferred local binding; loops, method lambdas and element results use that type. Read methods such as `any` preserve the list for reuse. List compatibility is recursive: a known list element cannot fit a scalar element, including at deeper nesting levels. An empty literal without an expected type remains unknown (it does not establish a list shape); with an expected list type it uses that type. Thus `[[], [1]]` and `[[1], []]` remain compatible. This tightens previously untyped heterogeneous lists and makes inferred copy elements copy on indexing; non-copy payloads still move. Function parameter and `pub` return types must be written. Private functions may omit the error set (§8) but not the success type, except with `= expr` bodies where the return type may be omitted for private functions.

When joining branch types in an `if` expression with an `else`, a `match`, or the exits from `break` in a `loop`, known list types join recursively by element type. Agreement preserves the list type. A known list paired with a known non-list, or lists with incompatible nested types, gives E0401. Unknown values keep the existing result fallback while known list conflicts still give E0401. A `never` value allows another known list type to flow through. A bare `break` contributes `void` to its own loop, and a `loop` without a returning exit has type `never`. Where a type is expected and one branch or exit has no known type, a number, string, `bool`, struct, list or `Option` of another type in the others is still E0401; so is such a fallback of `catch`, or of `unwrapOr` on an `Option` or error union. When an error union is explicitly expected, each branch or returning loop exit is checked against it (§8.2). Lists remain outside the M1 native subset (§19).

### 4.9 Copy vs move
Copy types: all primitives, integer-backed distinct types (§4.7), refined number types (§4.10), `&T` (shared borrows), capabilities (§10), the std handle types `Id<T>`, `Pid<M>`, `Duration`, and `Instant`, fixed arrays and tuples of copy types. Every other type—including all user structs and enums—moves. Duplicate explicitly with `x.clone()` (trait `Clone`). There is no copy opt-in.

### 4.10 Refined number types [M3]
`type Percent = u8 in 1..=100` is a distinct, non-generic type (`type R<T> = T in ...` is E0417), copy because its base is (§4.9), whose values are the integers (or floats, for `f32`/`f64` with a `..=` range) of the base type within the comptime range. It is checked at construction, so every value in hand is in range:
- a literal or comptime value out of range is E0416 (`let p: Percent = 0`);
- `Percent.tryFrom(x) Option<Percent>` checks at run time; `x as Percent` traps (panics) when out of range;
- `p as u8` converts to the base type and never traps (no conversion is implicit, §4.2); operators are those of the base type and yield it, so `p + 1` is a `u8` and must be converted back to be a `Percent`.

Refinements are contracts the compiler knows: a parameter of type `Percent` acts as `requires 1 <= p && p <= 100` and a result as the matching `ensures`, both always checked at construction rather than only in debug builds. A `requires` clause may then use the range without restating it, and property tests (§17) generate only in-range values.

---

## 5. Control flow and patterns [M1]

### 5.1 if / while / loop / for
```
if x > 0 { a() } else if x < 0 { b() } else { c() }
if let Circle(r) = shape { print("${r}") }
while let Some(line) = reader.next() { ... }   // loops while there is a next line
for i in 0..10 { }            // range, exclusive
for (i, x) in xs.enumerate() { }
for { name, .. } in users { }      // destructuring pattern
```
`for` consumes the iterable (`for x in list` moves each element out and consumes `list`); iterate by borrow with `for x in list.iter()` (yields `&T`) or `list.iterMut()` (yields `&mut T`).

The condition of `if` and `while` must be a `bool`, and `for` needs a range, list, slice, array, map, set or iterator; a value of another type is E0401. The ends of a range are integers (E0401).

When a `for`, `match`, `if let` or `while let` pattern destructures a resolved borrowed tuple, each slot with copy evidence is copied. A branch or condition can match a borrowed tuple parameter, an indexed element of a checked borrowed list, an explicit borrow such as `&xs[i]` or `&mut xs[i]` from a list with checked tuple elements, or a borrowed iterator item from `next()!` or `next().unwrap()`. A checked standard list lookup with `first()`, `last()`, `get(i)` or `getMut(i)` preserves the element's tuple slots. For a checked standard map lookup with `get(k)` or `getMut(k)`, the key argument must match and the map value must have a known tuple type. The `getMut` payload is exclusive and the other lookup payloads are shared. A `Some` pattern or an unwrap can destructure that payload or the payload of an iterator result. An immutable alias preserves checked tuple evidence. A non-copy value slot binds a view using the tuple’s shared or exclusive access. For example, `for (user, n) in users.iter()` can call a shared method on `user` and pass `n` by value. Moving the referent or one of its non-copy fields is E0702. Mutating a shared view is E0301. A copied reference keeps its own access and loans, and a reborrow through a shared tuple stays shared. The view retains the source loans through last use, and an owned copy needs no item loan. Wildcards skip their slots. Nested tuple patterns apply the same rules to their slots. When the scrutinee leaves the tuple shape or any slot unresolved, the unchecked bindings use the ordinary pattern fallback and keep their possible source loans. A missing copy fact alone does not make a match or let condition a move out of the borrow.

For a direct generic call such as `pairOf(value)` returning `List<(T, i64)>`, the checked argument type determines the `T` slot when inference resolves it. Both `iter()` and `iterMut()` retain the resulting slot types, including when their `next()` result is unwrapped. Unresolved substitutions keep the existing list inference fallback.

A numeric projection of a resolved borrowed tuple can also supply a view, including a view of a whole nested tuple. An inferred local alias can retain the view and its loan. Passing the view to a reference parameter reborrows it, including through an immutable local lambda with a written or contextually inferred reference parameter or an immutable alias of that lambda. An owned callback result releases the input loan after its last use in the call. A result that retains a reference to the input keeps the loan through the last use of that result. Passing it to an owned parameter, including a generic or indirect call, inserting it into a list or tuple, storing it in an owned struct field or constructor payload, or assigning it to an owned place requires an owned value and yields E0702. Local declarations that destructure borrowed tuples require copy evidence for each bound slot. A resolved standard list lookup preserves this evidence through both `!` and `.unwrap()`, including through immutable aliases. A copied scalar can outlive a write to the source list. Struct field patterns within a borrowed tuple also require copy evidence for their bindings.

On a resolved standard iterator, zero-argument `enumerate()` yields an `i64` index and the original item. A direct `for` loop over `list.enumerate()` also types its two pattern slots. The index is an owned copy, and a borrowed item keeps its source loan. Nested tuple patterns and wildcards preserve the correspondence between bindings and iterator item slots. An iterator can be used directly, parenthesized, or through a binding with resolved item evidence. Calls with positional, named, or spread arguments to `enumerate()` keep the existing fallback. Native lowering remains limited to range-based `for` loops (§19).

The checker applies owned iteration rules to `while let Some(item) = expr` when the pattern has one unqualified `Some` case with a name binding and the call produces a prelude `Option<T>` with a supported owned payload. The supported payloads are integers, `bool`, `char`, `f64` and `String`. The checker recognizes a direct call to a function with that result type, or a prelude `Some` constructor of a literal or string template. Each successful iteration binds a fresh payload, which copies or moves according to §4.9. Fallthrough and `continue` can return to the condition, keeping borrows used there live along those paths (§7.4).

For the checked reference payloads described in §4.8, `while let Some(item) = expr` evaluates the scrutinee before binding the payload on each successful iteration. The payload keeps the resolved struct declaration, access mode, and loans of its source, including through aliases. Reading a borrowed Option or extracting a shared reference payload leaves the holder available for the next iteration. Extracting an exclusive reference payload by value moves the holder, so a reachable next condition cannot use that same holder again. Each iteration ends the payload binding on fallthrough, `continue`, and `break`. References saved outside the iteration keep their loans and remain usable while their referents live. Borrows used by a later condition stay live along backedges from fallthrough and `continue`. If a loop extracts from an iterator that is reassigned on a backedge, a saved item can retain loans from each reachable source after the loop. The checker propagates these loans through cursor assignments across iterations, including reassignment in a match arm.

For other patterns and scrutinees, the checker evaluates the condition and carries its source loans into the pattern bindings as in `match`. This includes qualified, nested and field patterns, rebindable Option holders, and methods whose results may borrow their receiver, such as `reader.next()` above. A zero-argument `next()` on a resolved standard iterator advances the cursor without moving the iterator (§7.7). Unresolved payloads use the usual visibility fallback.

### 5.2 match
- Exhaustive: a `match` on a value whose type the checker knows covers every value of that type, whether the value is owned or borrowed. Numbers, `char`, strings and the other types without a fixed set of values need `_` or a name. Outside a match on a struct or a tuple, a slice pattern in the arms of a match on a value that is not an owned enum counts as matching every value, as the checker does not yet tell which lengths are left out. E0501 names missing patterns and offers a fix that inserts arms for them, for an owned enum all at once and otherwise one at a time. The parts of a struct or tuple count: arms for `{ t: A, .. }` and `{ t: B, .. }` cover a struct whose `t` has the cases `A` and `B`. A `bool` part is covered by `true` and `false`; a pattern with any other literal or a range does not count, even one that matches every value, so the rest needs `_` or a name. Neither does a slice pattern other than `[..]` or `[...rest]`. Inside a struct or tuple, the length of an array is not enforced yet, so `[a, b]` does not cover a `[2]T`. A tuple directly inside a case, as in `Some((true, _))`, is not looked into. A part of a type without values, such as `never`, needs no arm. A match that is too large to check is E0501 as well and needs a last arm `_`. E0501 also covers a pattern that cannot match the enum: an unknown case, the wrong payload arity, or a struct, tuple, slice or literal pattern.
- Arms are tried top to bottom; guards `if cond`, where `cond` must be a `bool` (E0401). Unreachable arm is warning W0502.
- The values of all arms must agree on one type (E0401), whatever the type of the matched value. Where an error union is expected, each arm is checked against it instead (§8.2). In a `match` on a value that is not an enum, arms that give values of different error sets are left to the place that takes them. When a `match` ends a function without a return type, that type is `void`.
- Matching on a value moves out the bound parts unless matching a borrow (`match &x`, or a `&T` scrutinee), in which case bindings are borrows.
- Comparison operators auto-dereference: if one operand is `&T` and the other `T` (or both are borrows of `T`), they compare as `T` values. Arithmetic and compound-assignment operators likewise auto-deref a `&T` or `&mut T` operand when `T` is a copy type (`x % 2 == 0` with `x: &i64`; `x += 1` with `x: &mut i64` updates the referent). These are the only auto-derefs besides method receivers and field access.
- A lambda passed to a `fn(&T)` parameter receives the borrow as its parameter; no `&` is written (`xs.iter().filter(x => x > 0)`).
```
fn describe(s: &Shape) &str = match s {
    Circle(r) if r > 100.0 => "big circle",       // r: &f64 compared with f64
    Circle(_) => "circle",
    Rect(w, h) if w == h => "square",
    Rect(..) | Empty => "other",
}
```

### 5.3 Patterns in let, params, lambdas
Irrefutable patterns are allowed in `let`, `var`, parameters, lambda params, and `for`. Refutable patterns need `if let`, `while let` or `match`.

Every pattern is compared with the type of its value, which is read through a borrow:
- A literal or range must have the type of the value (E0401) and be in the range of that type (E0101). In `lo..hi`, which does not include `hi`, `hi` may be one more than the largest value of the type: `0..256` matches every `u8`. A string literal also matches a `String`. An integer literal also matches a distinct type (§4.7) when it is in the range of the base type.
- A struct pattern needs a struct, a tuple pattern a tuple with as many parts, and a slice pattern a list, slice or array (E0401). A struct pattern may name only fields that exist (E0308) and has to name all of them or end with `..` (§2, E0503), each at most once (E0310).
- On a value of an enum each of these is E0501 (§5.2).
- Parentheses around one pattern are that pattern: `Some((u))` is `Some(u)`.
- A case pattern needs its enum, and `ok` and `error` patterns an error union (E0501).
- In `match`, `if let` and `while let`, a name that is a case of an enum is that case: on a value of another type it is E0501, not a new name. A lowercase case of another module's enum is an exception. On a value of an enum that has no such case, a lowercase name is a new name.
- In `let`, `var`, `for` and parameters a name is a new name, also when it is a case of an enum. Only when the value has that enum's type and the case has no payload is it E0501, except for a parameter that is a name alone.

---

## 6. Traits and methods [M1 for methods; traits M2 except built-ins]

### 6.1 Methods
Methods live in `impl Type { ... }` blocks in the **same module** as the type. The receiver is the first parameter named `self` with type `Self`, `&Self`, or `&mut Self`. A bare `self` takes the receiver by value, like `self: Self`. Use `self: &mut Self` for exclusive borrowing. The forms `var self` and `mut self` are invalid.
```
impl User {
    pub fn new(name: String) User = User { name, email: None }
    pub fn greet(self: &Self) String = "Hi ${self.name}" // template: String
    pub fn rename(self: &mut Self, n: String) { self.name = n }   // no return type: void
    pub fn intoName(self: Self) String = self.name      // consumes
}
u.greet()
u.rename("Bo".toString())
```
Methods with a reference receiver auto-borrow it (`u.greet()` borrows `u`). Each other argument must have its parameter's type (E0401), as for a function. No extension functions: you cannot add methods to a type outside its module (E0601).

A program may not declare a method on a standard type under a name that the standard library has on that type (E0316): a list, set, map, string, number (`f32` included), `bool`, `char`, slice, array, iterator, `Option`, error union, capability or any other built-in type, however it is named (through an alias, a generic alias, a reference or parentheses, with or without its type arguments). A blanket impl such as `impl<T> Tr for T` may declare no name that the standard library has on any type. The reserved names are those of the standard library's declarations for the type, `clone` on every built-in type, and on an iterator also the list methods that the checker types there: `len`, `isEmpty`, `first`, `get`, `getMut`, `indexOf`, `contains`, `iter`, `iterMut`, `intoIter`, `dedup`, `reversed`, `sorted`, `sortedBy`, `push` and `insert`. The std method list in §7.1 also names methods that are not reserved. Structs, enums and distinct types are the program's own, and the rule does not apply to them; on a distinct type the built-in `clone` still comes before a declared one.

`Self` names the implementing type inside functions declared in an `impl` or a trait (§6.2). A use outside those contexts is E0308, including in a struct field, enum payload or error-set payload.

### 6.2 Traits
```
trait Display { fn fmt(self, out: &mut Formatter) void }
impl Display for User { fn fmt(self, out: &mut Formatter) { out.write(self.name) } }
```
An `impl Trait for Type` must appear in the module of `Trait` or of `Type` (orphan rule, E0602). An impl for `&T` counts as an impl for `T`: `impl Add for &Money` must appear in the module of `Add` or of `Money`. Traits may give default method bodies. No trait inheritance; a bound may require several traits (`T: Eq + Hash`).

An impl of a trait that the program declares matches the trait:
- it has every method of the trait that has no default body (E0603), and no method that the trait does not declare (E0604);
- each method has the trait's signature, with `Self` replaced by the implementing type (`&A` in `impl T for &A`) and the trait's type parameters by the impl's type arguments (E0605): the same type parameters with the same bounds, the same receiver, parameter types and result. Type parameters and parameters may have other names. A bare `self` is `self: Self`, and an omitted result is `void`; a method with an `= expr` body writes its result type. Types are compared whole, after aliases are expanded: `&str` is not `String`, and `&T` is not `&mut T`. A type that does not resolve matches nothing;
- a method that the trait declares `pure` is `pure` in the impl, with no effects that the trait's does not list (E0307, §3.1).

A name after `impl` and before `for` that is not a trait is E0308, and a wrong number of type arguments for it is E0309. Bounds and built-in traits (§6.5) are not covered by these checks yet.

### 6.3 Operator overloading
Only via std traits: `Add Sub Mul Div Rem Neg` (`+ - * / % -x`), `Eq` (`== !=`), `Ord` (`< <= > >=`), `Index` (`[]`). No other operators are overloadable. Operator traits take `self` (and the right operand) by value, so `a + b` moves non-copy operands. For a non-copy `T`, `&a + &b` uses `impl Add for &T` if one is defined; its result (`Output`) is the owned `T` (`fn add(self: &T, rhs: &T) T`), never a borrow; otherwise it is E0403 with a fix-it suggesting `a.clone() + b.clone()`.

### 6.4 Structural `dyn` [M2]
`dyn Trait` is a fat pointer (data + vtable). Any type whose methods structurally match the trait's signatures (name, parameter and return types) coerces to `dyn Trait`, Go-style, without an `impl`. `dyn Trait` values are owned (boxed in the current allocator) unless written `&dyn Trait`. Generic bounds (`T: Trait`) are nominal: they require an `impl`.
- Coercing to an owned `dyn Trait` requires a source type that is not borrow-carrying (§7.2): a `filter(p)` iterator over a borrow, or a non-escaping closure, cannot become `dyn Iterator` (E0703 when stored, E0705 when returned). `&dyn Trait` is itself a borrow.
- A `dyn Trait` value is **not sendable** (E0704) unless written `dyn Trait + Sendable`. `Sendable` is a built-in marker bound satisfied by types that own no borrows. A type-erased value (a `dyn T` without `Sendable`, or any other erased value) never satisfies `Sendable` and cannot be coerced to `dyn T + Sendable` (E0704):
```
let a: dyn Reader = FileReader { f }
let b: dyn Reader + Sendable = a          // ✗ E0704 `dyn Reader` is not Sendable
```
- `Sendable` is auto-derived only, from a type's structure; writing `impl Sendable for T` is E0711. Generic code that sends a value of type parameter `T` (via `send`, `spawn.start`, or a `dyn ... + Sendable` coercion) must declare `T: Sendable`, checked at the definition (E1301).

### 6.5 Built-in traits
`Clone, Eq, Ord, Hash, Debug, Display, Drop, Iterator, Add…Index`. `Drop` has `fn drop(self: &mut Self)` and runs when the owner ends (§7.5).

### 6.6 Display/Debug in templates
`"${x}"` requires `x: Display`; `"${x:?}"` uses `Debug`. Primitives, strings, and `Duration` implement both. Templates always produce `String` (§1.5).

---

## 7. Ownership and borrowing [M1]

### 7.1 Ownership
Every value has exactly one owner (a binding, field, element, or temporary). Assignment, argument passing, returning, and capturing **move** non-copy values. Using a moved-from binding is E0701. A borrowed non-copy value cannot be given to a place that owns its value: an owned parameter, a binding annotated with its owned type, an assignment, a field, a `...old` spread, an enum payload, a list or tuple slot, a by-value `self`, or a result of its owned type. Each of these is E0702. Moving out of a field is allowed only from an owned local that is then not used as a whole (partial move); moving out of a borrow is E0702.

```
let a = User.new(n)
let b = a
print(&a.name)       // ✗ E0701 use of moved value `a` (moved on line 2); fix: `let b = a.clone()`
```
Conditional moves: a value moved on any path is treated as moved after the join (E0701).

Operands of arithmetic, comparison and logical operators are read, not moved: in M1 they are numbers or bools. Moving a non-copy element out of a collection by index (`let u = xs[0]`) is E0702; clone it or borrow it (`&xs[0]`).

Known gaps in the M1 checker (the forms named are examples, not a complete list):
- Borrowed fixed arrays are only partly checked ([#153](https://github.com/ericsssan/mobius/issues/153)). The checker does not yet report some of them where an owned array is required, such as a borrowed parameter passed to a call, used in an annotated binding or returned. It also reports E0702 for some borrowed arrays of copy elements, such as list items from `first()!` and tuple slots passed to a call.
- The checker does not yet report some uses of borrowed non-copy values where an owned value is required ([#153](https://github.com/ericsssan/mobius/issues/153)). These include borrowed `self` in trait impls and impls of generic struct instances, associated functions, pipe arguments, generic parameters and pass-through calls, named arguments to a generic function that returns its borrow (`own(same(x: u))`), and indirect calls that lose the distinction between list and slice parameters. They also include some borrowed enum payloads, Option payloads bound by a nested, parenthesized or qualified pattern (`Some(Some(u))`, `Some((u, n))`, `Some((u))`, `Option.Some(u)`), payloads that went through an Option method such as `filter` or `orElse`, items read with `first()`, `last()` or `get()` from an owned list, some payloads of `Map.get`, items from slices and sets, items from `iter()` and `iterMut()` on `&mut List` parameters, items from list fields of borrowed parameters, items of a loop over a block (`for u in { xs }`), results of `iter().find(...)!`, whole borrowed tuples, slices used as owned lists, some callback parameters without a written type, unannotated lambdas returning into an owned type, lambdas that return a borrowed list for a function type with an owned one, and bindings whose type is lost through a loop. Other affected destinations include tuple literals inside another literal or payload (`Some((u, 1))`, `[(u, 1)]`, `W.A((u, 1))`), error payloads and `ok(...)`. A payload read with `asRef()!` and given to an owned place (`own(o.asRef()!)`) is not reported yet either. Places whose type is written through a type alias are affected too, for example a list or map: with `type Users = List<User>`, `xs.push(u)` on a `var xs: Users = []` and `return [u]` from a function returning `Users` are accepted.
- The checker does not yet report a borrow stored in some variables, mostly ones declared without a type ([#153](https://github.com/ericsssan/mobius/issues/153)). With `u: &User`, it accepts `xs.push(u)`, `xs.insert(0, u)` and `xs[0] = u` on a list, and `z = u` on a single value, for example when the variable was initialized from:
  - a call to a user-defined method (`var xs = m.users()`, `var z = m.one()`), and for lists also a clone of one (`var ys = m.users().clone()`); `mm.insert(1, u)` on a map from a method is accepted too
  - an associated function (`var xs = User.list()`), also followed by `.clone()`; assigning to a field of such a value (`r.val = u`) is accepted too
  - a clone of a list field of a borrowed parameter (`var xs = p.items.clone()` with `p: &P`), or of a list inside a list (`var xs = vs[0].clone()`)
  - `map(..)` or `filter(..)` then `toList()` on such a field (`var xs = p.items.map(x => x.clone()).toList()`)
  - a generic call (`var xs = gen(mks())`) or a call of a function value (`let g = mks`, then `var xs = g()`)
  - a tuple, by destructuring (`var (xs, n) = (mks(), 1)`) or from a slot (`var ys = pr.0`)
  - a loop binding (`for v in vs { var ys = v }`) or some `match` and `if let` bindings, such as the payload of a user enum or of an Option returned by a method

  It also accepts these after `var xs = []`. A variable destructured from a tuple is not reported this way, also when the tuple type is written: `var (xs, n): (List<User>, i64) = pairs()` then `xs.push(u)` or `xs[0] = u`, and `var (z, n): (User, i64) = onep()` then `z = u`, are accepted. On a map from a method or a function, or a map parameter, `mm[1] = u` is accepted, also with a written type (`var mm: Map<i64, User> = m.map()`). A push, insert or item assignment on a tuple slot (`pr.0.push(u)`) is accepted, also when the tuple has a written type.
- A bare case name is not always reported ([#153](https://github.com/ericsssan/mobius/issues/153)). For example, `let e = Go(u)`, `let es = [Go(u)]` and a later `e = Go(u)` on a `var` declared without a type are not reported yet.
- Elements and fields reached from a binding with a written type (`s.items[0]`, `xs[0][1]`, `ps[0].y`) take their copy fact from the written types: the binding's type, then each field's declared type, then the element type. A dotted type written in another module (`m.P` inside module `n`) stays unknown.
- A value whose type the checker does not know is treated as moved, and the E0701 note says so. This covers method results, tuples, and `for` bindings whose element type remains unresolved (§4.8). It rejects some valid programs, such as a method result passed on twice (`let n = xs.sum()` then `g(n)` and `g(n)`); annotate the binding (`let n: i64 = xs.sum()`) to supply the copy fact until those types are inferred. The annotation still has to pass type checking, including the checks for unknown values in §10. Operators only read their operands, so `n + n` is fine without the annotation.
- Std methods. A method call on a receiver whose type is known uses that type's `impl` (its `self` mode decides). For a std type (a slice, array, `List`, `Map`, `Set`, `String`, `&str`, `Option`, `Iter`), the std methods below apply; this is the one list the checker uses (§7.2–§7.4 refer to it).
  - Borrow the receiver (not moved): `clone`, `push`, `iter`, `iterMut`, `get`, `getMut`, `len`, `isEmpty`, `contains`, `first`, `last`, `pop`, `insert`, `remove`, `keys`, `values`, `toString`, `sum`, `count`, `map`, `filter`, `bytes`, `chars`, `parse`, `join`.
  - Borrow it mutably (`&mut self`; the receiver must be declared `var`, E0301). This list refines the one above: these methods never move the receiver, they borrow it mutably: `push`, `pop`, `insert`, `remove`, `iterMut`, `getMut`, `clear`, `sort`, `reverse`, `append`, `extend`, `truncate`, `set`, `swap`, `retain`.
  - Return a borrow of the receiver (the result keeps it borrowed, §7.4): `iter`, `iterMut`, `get`, `getMut`, `first`, `last`, `keys`, `values`, `chars`, `bytes`, `trim`, `asStr`, `split`, `lines`, `splitWhitespace`, `windows`, `chunks` (`iterMut` and `getMut` exclusively).
  - Keep what the receiver and arguments borrow (adapters and unwrapping): `map`, `filter`, `enumerate`, `zip`, `skip`, `take`, `rev`, `copied`, `cloned`, `chain`, `flatMap`, `peekable`, `stepBy`, `takeWhile`, `skipWhile`, `inspect`, `find`, `max`, `min`, `unwrap`, `expect`, `unwrapOr`, `ok`, `orElse`, `next`. Resolved `filterMap` calls also keep these loans (§4.8).
  - Return an owned value: `clone`, `len`, `isEmpty`, `contains`, `toString`, `sum`, `count`, `parse`, `join`, `collect`, `toList`, `forEach`, `any`, `all`, `position`, `push`, `pop`, `insert`, `remove`, `toUpper`, `toLower`, `startsWith`, `endsWith`, `eq`, `cmp`, `abs`, `sqrt`, `isSome`, `isNone`, `isOk`, `isErr`, `containsKey`, `clear`, `sort`, `reverse`. A resolved list `fold` follows its seed type and can retain input loans when the result carries a string view (§4.8).
  - Std collections and strings. When the receiver is known to be a std `List`, `Map`, `Set`, `String`, `str`, slice or array (resolved, not by spelling: a type of that name declared in the module where the type is written, or a generic parameter of that name, is not std), these also read it: `trim`, `asStr`, `split`, `splitWhitespace`, `lines`, `windows`, `chunks`, `collect`, `toList`, `forEach`, `fold`, `any`, `all`, `position`, `find`, `toUpper`, `toLower`, `startsWith`, `endsWith`, `eq`, `cmp`, `containsKey`. These consume it: the `into*` conversions (`intoIter`) and `drain`. Any other name on such a receiver moves it.
  - Unknown methods. A method not declared by a known receiver type moves the receiver unless its resolved std type lists it as borrowing. A resolved named type with no explicit `clone` implementation retains the implicit borrowing `clone` operation used by the move diagnostic fix; an explicit implementation takes precedence, including by-value `self`. Unknown receivers move even for `clone` and other std method names. Inferred std values use their resolved type, including a function return type resolved in the callee's module; unrelated declarations and module aliases named like std types do not change this. For loans, an unknown method is assumed to return a borrow of its receiver.
- A lambda borrows its captures (§7.6) when passed directly to a non-escaping `fn` parameter of a top-level function, or bound directly to a local (`let g = () => u.age`); the local then holds those borrows (§7.2). A lambda passed to a method (including the std iterator adapters) counts as escaping and moves its non-copy captures in.

### 7.2 Borrows
`&T` is a shared (read-only) borrow; `&mut T` is an exclusive borrow. Borrows are created explicitly with `&x` / `&mut x`. A borrow parameter must be passed an explicit borrow at the call site: `total(&prices)`, `addTax(&mut prices)`. Passing an owned value where `&T`/`&mut T` is expected is E0712, with a fix-it inserting `&` (or `&mut`). Method receivers stay implicit, as in Rust: `list.push(x)` borrows `list` mutably without `&mut`, and `u.greet()` borrows `u`. `&` or `&mut` applied to a temporary (`area(&Circle(1.0))`, `fill(&mut List<u8>.new())`) borrows it until the end of the enclosing statement; there is no lifetime extension. Using such a borrow after its statement is E0713 (`let r = &make()` then `use(r)`). This includes a temporary auto-borrowed as a method receiver: `let it = makeList().iter()` then iterating `it` is E0713, as is `let n = makeUser().name()` when `name` returns `&str`; fix: bind the temporary to a local first. A value already of type `&T` is passed as is (`f(s)` where `s: &T`). `&mut x` requires `x` declared `var` (or itself `&mut`), and so does calling a method that takes `&mut self` (E0301). Assigning to a field or an element through a `&T` is E0301 too.

A statement may not start with `&` (§1.3), so a borrow as a block, `if` or `match` tail is parenthesized:
```
let r = if useA { (&a) } else { (&b) }    // r borrows a or b
fn bad() &User { let u = User.new(n); (&u) }   // ✗ E0707
```

A borrow taken through a reference binding (a reborrow) also restricts access to that binding while it is live: after `let r = &mut v` and `let r2 = &mut r.x`, using `r` while `r2` is live is E0708 (E0709 for writing through `r` while `let r2 = &r.x` is live). The same holds when `r` is passed to a function whose result is tied to it. A reborrow can outlive an intermediate reference binding while the referent lives. This includes aliases of items from a shared list borrow or a direct, resolved standard list `iter()` or `iterMut()` loop, and aliases of checked Option reference payloads extracted by `!` or `.unwrap()`.

Resolved standard iterators preserve the item type, declaration, and access mode through `filter`, `skip`, `rev`, `take`, `peekable`, `stepBy`, `takeWhile`, `skipWhile` and `inspect`. A compatible `chain` can yield items from either input, so extracted references retain both inputs' item loans. `zip` and `enumerate` produce tuple items. Each binding in a tuple pattern, including a nested tuple pattern, uses the type and access mode of its corresponding slot. A slot with incomplete storage evidence keeps the possible source loans through its last use. A slot drops those loans only when its storage is known to be owned. `map`, `flatMap` and `filterMap` use the checked callback result to establish item storage. On a resolved standard iterator, a positional inline `filterMap` callback supplies the declaration and access of its payload to loop bindings and extracted items when it returns a checked prelude `Some(value)` or a complete `if`/`else` whose tails return checked prelude `Some(value)` or `None`. Every `Some` tail must agree on the resolved value type and access. An exclusive join requires each `Some` tail to return the unchanged, unshadowed callback parameter. A `None` tail contributes no item or source loan. A borrowed payload retains the source loans of the value returned by the callback through its last use. An owned payload follows its own copy or move rules. Callback forms without checked payload evidence use the existing fallback. `copied` and `cloned` yield owned items. Extraction with `next()`, `nth(i)`, `find(f)`, `last()`, `min()` or `max()` follows the iterator's item storage. A zero-argument `next()` advances a resolved standard iterator in either a `let` or a `var` binding, including a cursor stored in a tuple element. This applies to resolved producers such as string `lines()`, `splitWhitespace()`, `bytes()` and `chars()`, and list `windows(n)` and `chunks(n)`. The iterator remains available for later calls, including on a loop backedge. In `for`, `match`, `if let` and `while let` patterns, a shared iterator item copies and remains read-only. In a `for` loop over a resolved standard List or iterator, a whole element binding uses the checked declaration and storage, including inside a resolved tuple pattern. A reference item retains its access through inferred aliases. Passing a borrowed non-copy item to an owned parameter, binding it to its written owned type, or returning it as that type is E0702. Owned elements can be transferred, and scalar reads with copy evidence do not extend the item loan. A plain assignment such as `saved = n` copies a checked scalar iterator item into a single owned scalar binding of the same type. This also applies through an inferred alias of the item. The destination carries no item loan after that copy. Assigning to a reference binding retains the applicable loan and move rules. The loop keeps the iterable’s loans live through iteration, and an item saved outside the loop can keep its source borrowed through its last use. An exclusive item retains exclusive access and moves when used by value. Calling a shared or mutable receiver method, or passing the item to a reference parameter, reborrows it for the call. A shared item cannot be reborrowed mutably. Both keep their source loans through last use, including through aliases. A reference item from a resolved list iterator or a written `Iter<&T>` or `Iter<&mut T>` can use the visible methods of its referent and of projected fields. For example, `item.name.len()`, `item.tags.iter()` and `item.note.clone()` borrow fields with resolved standard receiver types. The same rules apply after extracting the item with `next()!` or `next().unwrap()`, including when a binding destructures the unwrapped tuple. A zero-argument `next()` with a resolved value item keeps that item’s storage through either unwrap form, a simple `Some` pattern, and stable aliases. Passing a borrowed non-copy item to a parameter of its owned type or returning it as that type is E0702. A typed scalar read copies the referent without taking its reference or extending the source loan. A mutable reference parameter requires exclusive access, including when the unwrap is passed directly. An ordinary move of an exclusive iterator reference still consumes that reference. For a list with known tuple element types, `iter()` and `iterMut()` retain those slot types through named cursors, loop bindings and unwrapped items. A copied scalar from tuple destructuring does not extend the iterator’s source loan. Owned items follow their resolved copy or move rules. A type declaration or generic parameter that shadows a primitive name does not inherit that primitive’s copy rule. `find()` on a borrowed list can also supply a reference payload. These rules require the standard receiver and the supported positional call shape. A user method of the same name uses its declared receiver mode and result. For a resolved standard Option, `filter` preserves the payload and `map` follows the callback result. The callback can return the input reference, reborrow a field through it, return a captured reference, or call a function that returns one. The resulting reference keeps the loans it depends on. A callback that returns an owned value gives the payload its own storage. Option `or` and `unwrapOr` preserve reference evidence when both alternatives supply references.

This also applies to reborrows of reference elements bound by tuple patterns in declarations, matches and if-let conditions, including nested patterns, and through an unwrapped map lookup. The checker keeps the source loans for these bindings. A tuple call, tuple literal or tuple parameter can supply separate storage evidence for each element. For a reassignable tuple, an element needs reference evidence from every path reaching the pattern, including whole-tuple and indexed-field assignments. A write with a known incompatible reference shape is E0401, including in a lambda that captures the tuple. Calls to a resolved single-parameter generic function of the form `fn f<T>(x: T) T` preserve the argument's storage and loans. A direct call to a lambda bound to an immutable local or an immutable alias carries the lambda's captured tuple writes into the caller. A conditional write joins the loans from all reachable paths. Loans written by a call follow the same scope and last-use rules as direct assignments. Borrowing an owned element still borrows its local storage, even when another element carries a reference. The original referent stays borrowed through the result’s last use. A reborrow requires evidence that the binding holds a reference. Borrowing an entire owned value, such as a list or Option that contains references, also borrows that value’s storage. This applies to containers produced by an `if`, `match`, block or call. Using the borrow after the container goes out of scope is E0707 even if the referents of its elements are still live.

**Where borrows may live.** A borrow type (`&T`, `&mut T`, `[]T`, `&str`, `dyn` borrows, or any type containing one—"borrow-carrying" types such as iterators) may appear only as:
1. a function parameter type;
2. the type of a local binding (inferred or written) inside a block;
3. a function return type, under rule 7.3.

Non-escaping function values (a `fn` parameter not typed `escaping`, and any lambda that captures locals by reference) are also borrow-carrying. Generic type arguments may not be borrow-carrying (§13): E0703 for a generic struct or enum, E1302 for a generic function.

It may **not** appear in struct fields, enum or error payloads (E0703), list, map or set element types (E0703), process messages (E0704), captures of escaping closures (E0705), or `const`s (except `&str` literals, which are static).

E0703 applies to a written type after its `type` aliases are expanded, including aliases of another module and borrows inside tuples. So with `type R = &i64`, a field `x: R`, a payload `A(x: R)`, a `List<R>` and a `const C: R` are E0703, while a parameter `x: R` is accepted. A type argument of a declared generic struct or enum may not hold a borrow in any position, a parameter included (`Wrapper<&T>`). A generic alias counts by its expansion: with `type L<T> = List<T>`, `L<&T>` is E0703, while an argument the alias does not store is accepted. The prelude `Option<&T>` is accepted outside storage. The signature of a `fn` type does not count as a borrow in a payload, a type argument of a generic struct or enum, or an alias; written directly in a struct field, a `&` in it is E0703.

E0301, E0702, E0706, E0707, E0709 and E0712 also apply after `type` aliases are expanded.

An argument of a direct function call for a parameter written `&T` or `&mut T`, and the initializer of a `let` or `var` with such a written type, must refer to a `T`, or be one, when both types are known (E0401). A `&String` is accepted where `&str` is written, including as the success value of an error union.

A reference is also checked by its pointee elsewhere, such as in an assignment or a returned value: it is accepted where a value of that type is expected (moving a non-copy value out of it is E0702, §7.1), and a pointee that does not fit is E0401. The checker knows the pointee of `&x` and `&mut x`, and of a parameter, binding or return type written `&T` or `&mut T` where `T` is a type parameter or the plain name of a primitive, distinct type, struct or enum.

A `&T` given where `&mut T` is declared is E0401 in these forms: an argument of a top-level function, of a method of a non-generic struct, or of a function value or lambda with a written parameter type; the result of a function with a written `&mut T` result; the value of a `let`, `var` or assignment to a binding with a written type; an `Option` payload or tuple slot of such a value; a branch or `break` that gives one of these values; and the result of a lambda where a function type is expected. So is a function that takes `&mut T` given where a function type with `&T` is written. Calling a `&mut self` method is E0301 when the receiver is a parameter or binding that holds a `&T`, a field or element reached through one, or a `&T` to a struct returned by a method of a non-generic struct. A method called on `self`, or on a binding declared from it without a written type (`let a = self`), is an exception: its arguments are not reported, and the `&T` it returns is reported only when returned as a `&mut T` result. Other forms are listed under Known gaps.

Known gaps in the M1 checker:
- A `&T` where `&mut T` is declared is not reported yet in these forms: a `&mut self` call through a trait method, on a reference returned by a top-level function (also once bound with `let`) or on a tuple slot; an argument of an associated function or enum method, including `S.method(r)`; a function passed to a method or kept in a tuple slot; `r |> f()`; a mode that comes from a type parameter, as in `run(w, r)`, and the result of a generic function with more than one parameter; a payload bound by `match` or `if let` on a user enum or an `Option<&T>` behind a reference; a slot bound by a parameter pattern or by `match` on a tuple; the result of a function value or lambda, of an associated function, of `unwrapOr`, or of `unwrap` on `Some(r)`; an assignment to a binding with an inferred type; a result declared `!&mut T`. Nor is it reported for: an argument of a method called on `self` or on an alias of it, as in `self.m(r)`, or of a method of a generic struct; a `&T` returned by a method in either of those cases, given as an argument (`w(self.peek())`), bound with `let`, assigned or used as a `&mut self` receiver; a `&mut self` call on a `&List<T>` or `&Map<K, V>` returned by a method, as in `r.all().push(1)`; a binding made by `match` or `if let` on a local `Some(r)`, including `let o = Some(r)`; the binding of a plain pattern, as in `match &s { x => w(x) }`; and `unwrap` through `&mut` of a binding that holds `Some(r)`, as in `var o = Some(r)`, `let p = &mut o`, `w(p!)`.
- `var o = r` with `r: &S`, followed by `h(&mut o)` for `h(e: &mut &S)`, is wrongly refused with E0401.
- E0712 is checked only for arguments to top-level functions whose parameter is written `&T` or `&mut T`, when the argument is a binding (or a field) that does not hold a borrow. Method arguments and `[]T` parameters are not checked yet.
- In a direct call to a non-generic function using named arguments, the checker compares a known shared argument's pointee with the written shared parameter at its bound slot. This includes positional arguments in a mixed call. It checks recoverable `List`, slice, and array kinds along the sequence element chain and compares array lengths when both are integer literals. This evidence can come from immutable written bindings, direct borrows and inferred immutable aliases. Other expressions, such as call results, can still lose written sequence kinds and lengths during lowering, and computed lengths remain unresolved in this check. The checker retains its existing lowered-type comparison where shape evidence is incomplete. Direct list recursion tolerates unresolved type parameters, while nested `Map` key and value comparisons use the existing stricter compatibility checks. Passing the call check alone therefore cannot establish reference identity for iterator inference.
- E0703 covers written types: struct fields, enum and error payloads, `List`, `Map` and `Set` type arguments, type arguments of declared generic structs and enums, and a `const` whose type or initializer holds a borrow other than a `&str` literal. Types that are inferred rather than written, such as `Wrapper.One(&a)` with no expected type, are not covered. A non-escaping `fn` type itself is not reported yet in a payload, in a type argument of a generic struct or enum, or as a collection element inside a field or payload. A list literal of borrows (`[&a]`) or an enum payload (`Some(&a)`) is tracked like any borrowed value: returning it or keeping it past its owner is E0707. Messages (E0704) are not checked yet.
- A borrow of a temporary (E0713) is tracked when the temporary is borrowed into a `let`, `var` or assignment. A temporary in a `for`, `if let` or `match` head lives for the whole statement.
- References are not checked against `T` in every position yet. A pointee mismatch can go unreported, for example, on method and associated function arguments, calls through function values, and references inside another type such as `Option<&T>` or a tuple slot. The same applies to the value of an `if`, `match` or `loop`, a closure result, a field or method result read through a reference, a generic function's `&T` result, `& &T`, and `&T` where `T` is a generic struct or a module-qualified name. A `&str` written where `&String` is expected is reported in calls and `let` bindings only. A borrowed slice (`&xs[a..b]`) and a borrowed list literal holding integer literals are not compared. The direct call and `let` check above does not compare lists, maps, unions, function types, type parameters or untyped literals, or two instances of one generic type with such a type argument. In a call to a generic function, a parameter built from a type parameter, such as `&T` or `[]T`, is not compared with a reference. A mismatch can also go unreported between shared references to tuples, arrays and slices, and for values whose type the checker does not record, such as a user enum payload bound by `match` on a reference, items of `xs.iter()` or `&mut xs` on a `&mut List`, `&xs[0]` or `xs.pop()!` on a `&mut List`.

### 7.3 Returning borrows (the only elision rule)
A function may return a borrow-carrying type only if it has **exactly one** borrow-carrying parameter (counting `self`); the result is tied to that parameter. Otherwise E0706. Exception: a function with **zero** borrow-carrying parameters may return `&str` only if every returned value is a string literal (static).

A return of type `&mut T` requires exclusive access. Returning a shared source gives E0401 at an explicit return or a body tail, including through aliases and branch joins. Field and index projections through shared references preserve shared access when returned as borrows. This includes fields of `self`, `List` and `Map` indexing, and nested chains such as `xs[0].inner` and `self.items[0]`. A reference extracted from a prelude `Option` with `Some(item)`, `o.unwrap()`, or `o!` keeps the payload's access mode. An exclusive reference can also be returned as `&T`.
```
fn first(xs: []i64) &i64 = &xs[0]                 // ✓ tied to xs
fn longer(a: &str, b: &str) &str = a              // ✗ E0706 two borrowed params; return String instead
fn name(self: &User) &str = self.name             // ✓ via self (&String → &str, §4.3)
fn make() &str = "lit"                            // ✓ zero borrow params, static literal
fn bad() &User { let u = User.new(n); return &u } // ✗ E0707 borrow of local `u` escapes
```

Known gaps in the M1 checker:
- What a value borrows is read from its initializer: `&x`, a binding that holds borrows, a call of a function returning a borrow (tied to its borrow arguments), `if`/`match`/block tails, constructors such as `Some(&x)`, list and tuple literals (`[&a]`), lambdas bound to a local, and method calls by the std method list in §7.1 (with its unknown-method default). A written type that carries no borrow normally suppresses that inference. A checked Map view (§4.8) keeps its source loan even in a written `List` binding. Conservative loans from List transformations, copied scalar lookups, and callback captures still follow the usual inference and annotation rules. Capturing a view does not establish that the callback returns it.
- A direct view return from a Map parameter remains accepted. A plain `List` return type does not carry that parameter's loan to the caller. Expressing the loan at that signature boundary or requiring an explicit copy there is a separate contract decision.

### 7.4 Aliasing rules (checked per function, flow-sensitive)
- While a `&mut` borrow of a place is live, no other borrow of that place (or overlapping place) may be used, and the owner may not be read, written, or moved (E0708).
- While any `&` borrow is live, the place may not be mutated or moved (E0709).
- A borrow is live from creation through its last use, including uses through a result or alias that carries it (non-lexical). A returned borrow (7.3) keeps its source parameter's argument borrowed for as long as the result is live.
- Disjoint fields of the same struct may be borrowed independently (`&mut a.x` and `&a.y`). Index projections never count as disjoint: `&mut v[i]` conflicts with `&v[j]` for any `i`, `j`.
- What an operand of a call, or an element or field of a literal, borrows stays borrowed until the call or literal is complete, so `two(&mut u, &mut u)` is E0708 and `two(&u, u)` is E0709. A parameter, element or field whose type is not borrow-carrying (§7.2), such as `i64` or `(i64, i64)`, holds no borrow.
- A method receiver is borrowed for the call: mutably when the method takes `&mut self` (for std types: `push`, `pop`, `insert`, `remove`, `iterMut`, `getMut`, `clear`, `sort`, ...), shared otherwise. The receiver is evaluated first, but its borrow counts only once the arguments are ready, so `v.push(v.len())` is valid; an argument that still holds a conflicting borrow of the receiver, or moves it, is refused. A `for` loop keeps what its iterable borrows borrowed through the whole loop, and `if let` / `match` bindings hold what the scrutinee borrows.

```
var v = List<i64>.new()
let r = &v
v.push(1)            // ✗ E0709 cannot mutate `v` while borrowed (borrow used on next line)
print(r.len())

var w = [1, 2, 3]
let first = &w[0]
print(first)         // last use of `first`
w.push(4)            // ✓ borrow no longer live

var u = User.new(n)
let m = &mut u
let n2 = &u          // ✗ E0708 `u` is mutably borrowed
m.rename(x)
```

Known gaps in the M1 checker:
- Liveness is judged on the source text: a borrow is live at a point if a binding holding it is used later in the text, except in another branch of the same `if` or `match`, or anywhere in an enclosing loop the holder was declared outside of. Paths that leave a branch early (`return`, `break`) are not taken into account, and a holder reassigned before its later use still counts as holding its old borrows: such programs are rejected though valid.
- A lambda bound to a local borrows every outer binding it names, except names bound anywhere inside the lambda (its parameters, `let`s, patterns): such a name is excluded across the whole lambda, even where an outer binding of the same name is used before the inner one is declared, so that use is not counted as a borrow.
- Two-phase borrows are not modelled: a mutating call whose argument uses a live borrow of the receiver (`v.push(r.len())` with `r = &v`) is rejected.

### 7.5 Drop and scope
A value is dropped when its owner goes out of scope (reverse declaration order), after `defer`s registered later in that scope (§8.5). Moved-from bindings are not dropped. Values overwritten by assignment are dropped first. There is no unwinding (§11): on panic, destructors of the panicking process do not run; its arena is freed wholesale.

A borrow may not outlive its owner: a binding from an outer scope that holds a borrow of a binding declared in an inner block, and is used after that block ends, is E0707 (`var r = &a` then `{ let b = 2; r = &b }` then `use(r)`).

Known gaps in the M1 checker: drop order and destructors are not checked; only the scope rule above is.

### 7.6 Closures
A lambda may capture locals. Captures are by **move** for non-copy types unless the lambda is non-escaping.
- **Non-escaping** lambda: passed directly as an argument to a parameter of function type and not stored (every function-typed parameter is non-escaping unless its type is `escaping fn(...)`). Non-escaping lambdas may capture borrows and refer to locals by reference.
- **Escaping** lambda: stored in a field, returned, sent, or passed to an `escaping fn` parameter. It must not capture borrows (E0705); non-copy captures are moved in.
- A non-escaping function value is borrow-carrying (§7.2): it may not be stored inside a value that is returned or stored in a field. Only `escaping fn` values (owning their captures) may be.
```
fn f(xs: &List<i64>, p: fn(&i64) bool) Iter<&i64> = xs.iter().filter(p)                // ✗ E0706 two borrow-carrying params (`xs`, non-escaping `p`)
fn evens(xs: &List<i64>) Iter<&i64> = xs.iter().filter(x => x % 2 == 0)                   // ✓ §7.3: one borrow-carrying param
fn g(xs: &List<i64>, p: fn(&i64) bool) List<i64> = xs.iter().filter(p).copied().collect()   // ✓ iterator stays local; result owned
```
- Type: a capturing lambda has an anonymous closure type that coerces to `fn(A) R` when passed to a non-escaping parameter and to `escaping fn(A) R` when it captures no borrows.
- A lambda stored inside a lazy iterator adapter (`.filter`, `.map`, ...) is part of that iterator value. While the iterator stays in a local, the lambda is non-escaping and may borrow locals. If the adapter is **returned** (storing it in a field or sending it is already E0703/E0704, §7.7), the lambda counts as escaping: its captures are copied or moved in (owned), it may not borrow any local (E0705), and the only borrow it may carry is the parameter the result is tied to under §7.3. Items produced by `map` and similar adapters must likewise be owned or come from the tied parameter (E0705).

```
let limit = 18
let adults = users.iter().filter(u => u.age >= limit)     // ✓ iterator in a local; lambda borrows `limit`
fn makeAdder(n: i64) escaping fn(i64) i64 = x => x + n    // ✓ copies n
fn multiples(xs: &List<i64>) Iter<&i64> {
    let k = 2
    xs.iter().filter(x => x % k == 0)                      // ✓ returned adapter; `k: i64` is copied in
}
fn bad(xs: &List<i64>, names: List<String>) Iter<&i64> {
    let banned = &names[0]                                 // banned: &String, borrows a local
    xs.iter().filter(x => x.toString() != banned)          // ✗ E0705 returned lambda borrows local `names`
}
fn bad2(xs: &List<i64>) Iter<&i64> {
    let y = 5
    xs.iter().map(_ => &y)                                 // ✗ E0705 item borrows local `y`, not `xs`
}
```

Known gaps in the M1 checker: captures are typed (a captured local keeps its type, and re-assigning a captured `let` is E0301), and move-or-borrow captures are checked for use after move (E0701, E0702; see the known gaps in §7.1 for how a lambda is judged escaping). E0705 is checked for a lambda that is returned (also inside a returned adapter chain, when the return type is borrow-carrying or a function type), stored in a struct literal field, or passed to an `escaping fn` parameter of a top-level function: it may not capture a binding holding a borrow of a local, a borrow-typed local, or a non-escaping `fn` parameter, nor borrow a captured local with `&`. Not checked yet: `escaping fn` versus `fn` coercion, sending, and the other borrow-carrying rules for function values. `pure fn` types (E0307) belong to the effects work (§3.1).

### 7.7 Non-escapable values
Values of borrow-carrying types follow the same placement rules: they live in locals and parameters only.
- The std iterator and adapter types (`Iter<I>`, and the values returned by `.iter()`, `.iterMut()`, `.filter`, `.map`, `.enumerate`, ...) are built-in **non-escapable** types whose item type `I` may be a borrow. Mobius has no lifetime syntax; such a type is written with its item type only: `list.iter()` on a `List<T>` has type `Iter<&T>`, `list.iterMut()` has type `Iter<&mut T>`, and adapters keep the `Iter<...>` form with their new item type.
- A borrow or borrow-carrying item type (`Iter<&T>`, `Iter<(i64, &T)>`, `Iter<Iter<&T>>`) is permitted only for these std iterator types; it is the one exception to the no-borrow generic bound (§13, E1302). Any `Iter<&T>` value is itself borrow-carrying (§7.2): it may not be stored in a field (E0703), sent (E0704), or coerced to an owned `dyn` (§6.4), and it may be returned only under §7.3 (exactly one borrow-carrying parameter).
- The exception covers only the std iterator types themselves: a user type parameter can never be bound to a borrow item type. `fn total<T: Add>(it: Iter<T>) T` called with `xs.iter()` binds `T = &i64`, which is E1302. Use `total(xs.iter().copied())` (owned items) or a non-generic function such as `fn total(it: Iter<&i64>) i64`.
- A direct call with all arguments passed positionally to a named function whose written return type resolves to std `Iter<I>` retains the iterator's receiver identity for ownership checks. Unannotated single-name immutable locals and aliases retain that identity, so a borrowing adapter such as `map` or `filter` leaves the receiver usable. The call and adapter result retain their source loans under §7.3–§7.4. Iterator item inference and native support follow their existing limits.
- Direct named or mixed calls to non-generic functions also retain this identity when every parameter has an explicit, compatible argument and the call has one proven shared source. The source must have a known integer, Boolean, character, or `String` pointee, or a standard list of those types with every nested list kind known. Standard list names in the signature are resolved in the defining module. Other arguments must have checked integer, Boolean, or character types. A local's annotation alone cannot prove its value or written sequence kind. Calls with unresolved sources, erased sequence kinds, arrays, slices, or omitted defaults retain the fallback.
- On an iterator with that identity, `map` and `filter` also preserve the result's iterator identity when called with one positional unary callback. For `filter`, the callback must have a known `bool` or `never` result with evidence from the predicate itself, such as a checked return signature or a body without unchecked explicit returns. A stored predicate or alias without that evidence keeps the existing fallback. Unannotated single-name immutable locals and aliases can retain the iterator identity for further adapter calls.

### 7.8 Arenas and handles
For graphs, caches, and cyclic structures use `std.arena.Arena<T>`, which owns its elements and hands out generational handles `Id<T>` (copy type: index + generation). `arena.get(id) Option<&T>` is `None` if the slot was freed and reused. There is no shared ownership or interior mutability; `&T` never permits mutation.
```
struct Node { value: i64, next: Option<Id<Node>> }
var nodes = Arena<Node>.new()
let a = nodes.insert(Node { value: 1, next: None })
let b = nodes.insert(Node { value: 2, next: Some(a) })
if let Some(n) = nodes.getMut(a) {   // n: &mut Node
    n.next = Some(b)                   // cycle via handles ✓
}
```

### 7.9 Allocators
Each process has an implicit default allocator: a per-process arena (growable, freed when the process ends). All std allocations use it unless an explicit `Allocator` is passed (`List<T>.withAllocator(a)`). `Allocator` is a trait; std provides `PageAllocator`, `FixedBuffer`, `Arena`. Individual drops return memory to the current allocator.

---

## 8. Errors [M1]

### 8.1 Error sets
An error set is an enum declared with `error` (cases may carry data):
```
pub error LoadError {
    NotFound(path: String),
    Parse(line: i32, msg: String),
    PermissionDenied,
}
```
Error sets compose with `|`: `LoadError | FsError` is the union of their cases (case names must not collide, E0801). Only sets declared with `error` may appear before `!`. A set listed twice (`A | A!T`) is warning W0801, whose fix removes the repeat.
Error-set payloads follow the finite inline layout rule in §4.5.

The checker reports E0401 before `!` for locally declared non-generic structs and enums, type aliases (imported ones included), and types such as `i64`, `f64`, `String` and `List<i64>`. It also reports fully applied local generic structs and enums. An alias of an error set does not count as an error set in this position. With `type X = Er` and `type Y = X`, the fix for `Y!i32` replaces `Y` with `X`. With `type X = m.Er`, the diagnostic for `X!i32` has no fix.

Examples outside this diagnostic's current coverage include:

- tuples, `()`, `dyn T`, `&T`, `f32`, and standard-library types such as `time.Instant` and `time.Duration`;
- bare trait names, and generic types written without arguments, such as `S!i32` for a generic struct `S` or `List!i32`;
- a struct's own type parameter in a field type, as in `struct W<T> { f: T!i32 }`, or in a field's function type, and an enum's or trait's own type parameter in a payload or method signature, respectively.

### 8.2 Error unions
`E!T` is "either an error of set `E` or a value of `T`". `!T` (no set) means **inferred** error set and is allowed only as the return type of a private function (E0802 on `pub`, and E0802 anywhere else: a parameter, a `let` type, a field or a function type has no body to infer from). Exception: `main` may use `!T`. The success type `T` may not itself be an error set or an error union (`LoadError!LoadError`, `LoadError!(FsError!i32)` are E0401); list every set before `!`.

```
pub fn load(fs: Fs, path: &str) LoadError!User { ... }   // ✓
pub fn load2(fs: Fs, path: &str) !User { ... }           // ✗ E0802 pub fn must list its error set
fn helper() !i32 { ... }                                 // ✓ inferred
```
Return an error with `return error.NotFound(path: p)` (the set is taken from the expected type) or `return LoadError.PermissionDenied`. Inside a function returning `E!T`, a bare value of `T` is implicitly wrapped as success, and returning (or yielding as the body's value) a value whose type is an error set in `E` is an error return. If `T` is itself an error-set type (`E1!E2`), a value of a set named in `E1` is an error return and a value of `E2` is success; when the sets overlap, write `ok(v)` to force success.

One union converts to another only when the success types match and every set of the source is in the target (subset rule). The rule applies to every coercion, not only `try`: a `return`, a typed `let`, an argument. A `!T` value has no known set yet, so it converts only to another `!T` union; into a named set it is E0401 (and `try` on it is E0803). A mismatch is E0401 and names the extra sets.

### 8.3 `try`
`try e` evaluates `e`; if any error-union-typed call in `e` produces an error, the current function returns that error (coerced into the function's error set, E0803 if not a subset); otherwise the success value is used. `try` covers every error-union-producing call in its operand's postfix chain, so `try load(fs, p).filter(f)` unwraps `load(...)` before calling `.filter`. `try` is only valid in functions returning an error union (E0804). `try` on a `!T` value inside a function with a named set is E0803 until inferred sets are computed (see the known gaps below); `try` into another `!T` function is allowed.

### 8.4 Handling errors
`catch` handles an error inline, Zig-style:
- `e catch fallback`: if `e: E!T`, evaluates to the success value, or to `fallback` (evaluated lazily, only on error) for any error. `fallback` must have type `T` or diverge (`never`): `let n = parse(s) catch 0`, `let f = fs.open(p) catch return error.Missing`.
- `e catch err => body`: binds the error (`err: E`) in `body`, an expression or block that must produce a `T` or diverge (`return`, `panic`, `break`, `continue`).
- A catch must handle the error: produce a fallback value, diverge (`return`, `panic`, ...), or use the bound error meaningfully (log, wrap or rethrow it); `let _ = e` or a bare `e` statement does not count. A handler that discards it is E0806: `catch _ => {}`, `catch {}`, `catch ()`, and any handler on an `E!void` operand that neither diverges nor uses the bound error. Discarding an error union unhandled (`f()` as a statement, `let _ = f()`) is E0807.
- Result type `T`. The left operand must be an error union (E0805 otherwise). Like `try`, `catch` covers every error-union call in its left operand's postfix chain; the first error short-circuits to the handler, and temporaries created by the skipped part of the chain are dropped before the handler runs.
- Precedence: looser than every binary operator, tighter than `=>`, left-associative: `a || b catch c` is `(a || b) catch c`; `parse(s) catch 0 + 1` is `parse(s) catch (0 + 1)`. `x catch y catch z` is `(x catch y) catch z` and requires the result type `T` of `x catch y` to be an error union (E0805 otherwise).
- The handler form wins: `e catch x => body` always binds the error `x`; a fallback that is a lambda is parenthesized (`e catch (x => x + 1)`). `catch` cannot appear unparenthesized in a `match`/`if`/`for`/`while` head: write `match (x catch 0) { ... }`.
- With `try`: `try` is a prefix and binds tighter, so `try a catch b` is `(try a) catch b`, which is E0805 (the left side is no longer an error union) with fix-it "remove `try`" (when present). Re-raise from a handler with `catch e => return e` or wrap: `catch e => return error.Load(e.toString())`. A handler may itself use `try` on a different call.
```
let port = text.parse<u16>() catch 8080
let cfg = load(fs, p) catch e => {
    eprint("using defaults: ${e:?}")
    Config.default()
}
```
For per-case handling, match on the union:
```
let user = match load(fs, p) {
    ok(u) => u,
    error.NotFound(_) => User.guest(),
    error e => return e,
}
```
Patterns on `E!T`: `ok(p)` matches success, `error.Case(...)` matches one case, `error e` binds any error. `x!` unwraps or panics; use `catch` for a default.

A fallback without a binding on an `E!void` operand cannot use the error, so it must diverge (E0806 otherwise).

Known gaps in the M1 checker:
- Inferred `!T` sets are not computed from the body. Their membership is not checked, so `try` on a `!T` value in a function with a named set is rejected (E0803, with a note saying the set is not known), and a `match` on a `!T` value needs `error e` or `_`.
- A call through a fn-typed struct field (`s.f(x)`) is typed like any function value: its arguments and result are checked. An `Option<fn(A) R>` field is not callable directly; unwrap it first (`if let Some(f) = s.f { f(x) }`).
- A call through a field of a generic struct, or a field whose type names a type parameter, is not checked yet.
- `try` through a method in a postfix chain (`try load(p).filter(f)`) is not checked while methods are untyped.
- When a method supplies no expected callback result type, `try` in a direct lambda argument is not checked against that result type (§3).

### 8.5 `defer` and `errdefer`
`defer stmt` runs when the enclosing block exits by any path (normal, `return`, `break`, `try` propagation). `errdefer stmt` runs only when the **function** exits via an error return. Multiple defers run in reverse order. `errdefer |e| stmt` binds the error. Defers do not run on panic, so resources owned outside the process arena could leak; the runtime closes std `File`s, sockets and native-package handles (via their Rust `Drop`) of the dead process. A `defer` inside a loop body runs at the end of each iteration. An `errdefer` inside a loop body (or any inner block) is registered when reached and stays armed until the function exits, so on an error return every `errdefer` registered in earlier iterations runs, in reverse order; on normal exit of its block it is discarded.
```
fn openBoth(fs: Fs) !(File, File) {
    let a = try fs.open("a")
    errdefer a.close()
    let b = try fs.open("b")       // if this fails, a.close() runs
    (a, b)
}
```
Rules (checked in M1):
- `errdefer` is allowed only in a function returning an error union, `E!T` or `!T` (E0808). `defer` may appear in any block.
- The body is a statement or block of type void, in its own scope. Its statements follow the usual rules: an error union discarded there is E0807, so a fallible cleanup is written `defer f.close() catch e => log(e)`. A `defer` is never a block's value.
- The body may not leave itself: `return`, `try`, and a `break` or `continue` that targets a loop outside the body are E0809 (a loop inside the body may break out of itself). `try` in a defer body is E0809, not E0804, even in a function returning an error union.
- A `defer` or `errdefer` inside a defer body is E0810.
- In `errdefer |e|`, `e` has the function's error set when it names exactly one set and is scoped to the body. With several sets or an inferred set its type is not known yet, and any use of `e` is E0401 (note: error type not known yet; use `catch` or name one error set) until those bindings are typed.
- A cleanup that can fail handles its error in place with `catch`, since the body cannot `try` (E0809) or drop the union (E0807).
- Lambdas inside a defer body are their own functions; their `return`, `try`, `defer` and `errdefer` are not checked against the enclosing defer or function.

---

## 9. Absence: Option [M1, with the generic enums it needs; other generics M2]

Mobius has no null. A value that may be missing is an `Option<T>`, an ordinary enum from the prelude (usable without an import):
```
pub enum Option<T> { Some(value: T), None }
```
Every other type always holds a value. There is no special syntax for absence: `T?`, `??` and `?.` do not exist (E0014, whose fix rewrites `T?` to `Option<T>`), and `null` is an unknown name (E0308).
- Handle an `Option` with `match`, `if let` or `while let`, like any enum. A `match` must cover both `Some(..)` and `None` (or use `_`); a missing case is E0501 and the fix inserts its arm. Patterns nest: `Some(None)` matches an `Option<Option<T>>` that holds an empty inner option.
- `Option<T>` is a generic enum (§4.6): `Some(1)` is an `Option<i64>`; `None` takes its type from where it goes (`let x: Option<i64> = None`, a parameter, a return type), and `let x = None` alone is E0401.
- Matching a borrow (`match &opt`, or an `&Option<T>` scrutinee) binds borrows (`&T`), never moving out (§5.2). The checker enforces this with borrow checking.
```
fn label(u: &User) String = match &u.email {
    Some(e) => "user ${e}",            // e: &String
    None => "anonymous".toString(),
}
fn port(cfg: &Config) i64 {
    if let Some(p) = cfg.port { return p }
    8080
}
```

---

## 10. Capabilities [M1: Fs, Env, Clock, Stdio; M2: Spawn, Exec, Random; Later: Net, including TLS]

Effects are values. Mobius code has no ambient authority: opening files, reading env vars, reading the clock, network, randomness, spawning processes and starting OS programs all require a capability value. There is no way around this in Mobius source (no `unsafe`). Capability confinement is a **guarantee only for pure-Mobius dependencies**: a pure-Mobius `fn parse(s: &str)` that takes no capabilities cannot read files, secrets or the network. Native crates (§16) follow it by convention only; the OS sandbox limits them to the whole program's grant, not to the capabilities passed to them.

```
pub struct Caps {
    pub fs: Fs, pub env: Env, pub clock: Clock, pub stdio: Stdio,  // M1
    pub spawn: Spawn, pub exec: Exec, pub random: Random,          // M2
    pub net: Net,                                                  // Later
}
pub fn main(caps: Caps) !void { ... }
```
- `main` takes either no parameters or one `Caps` parameter (E1002 otherwise). The runtime constructs `Caps`.
- Capabilities are copy types and cannot be constructed by user code (E1001); only the runtime creates them. They may be passed, stored in structs, and sent in messages. Copying a capability gives no extra authority (every copy is the same grant, narrowed or not), so duplicating one is allowed by design.
- Signatures show effects: `fn fetchPrices(net: Net, url: &str) NetError!List<Price>`.
- Narrowing [M1 for `Fs`; Later for `Net`]: `fs.subdir("data/")` returns an `Fs` confined to that directory (resolved like test paths, §17: no `..`, no symlink escape); `fs.readOnly()` drops write, create and remove; `net.only("api.x.com:443")` allows only that host and port. Narrowing never widens: there is no operation that turns a narrowed capability back into a wider one, and a narrowed value passed on stays narrowed.
- `Exec` [M2] is the only way to start an OS program (`exec.run`, §18); no code can start one without it. `exec.only("git", args: ["status", "log"])` narrows it to a program, optionally with allowed leading arguments; narrowing resolves the program to an absolute path once (no `PATH` lookup at run time). `exec.run` passes an explicit environment (empty by default), closes every file descriptor except stdio, and children inherit the sandbox and count against the root caps. Allowed leading arguments do not stop option injection in later arguments (`git log --output=/x`): pass untrusted values after `--` where the program supports it.
- OS sandbox [M2; before M2 nothing is sandboxed, and native packages, which need it, are also M2]: every program **sandboxes itself**. The runtime of every binary built by `mobius build` (so `./target/app` too, as well as `mobius run` and `mobius test`) applies the OS sandbox in its first constructor, before any other runtime or native-crate code and before `main`, from the capabilities `main` declares (or a test is granted): Landlock and seccomp on Linux, the sandbox profile on macOS. File access follows each `Fs`, including narrowed paths (`fs.subdir("data/")`, `readOnly()`); `Exec` maps to the resolved program paths; `print`/`eprint` and `Stdio` keep stdout, stderr and stdin. `Net`: when `main` is granted no `Net`, the OS sandbox denies all network on every supported platform (Landlock and seccomp on Linux, Seatbelt on macOS). When `Net` is narrowed, Linux also filters ports at the OS layer; host restrictions (`net.only`) are enforced only by the runtime inside `Net`, which resolves the name, pins the resolved address for the connection, treats IP literals as hosts, and re-checks on each redirect (no DNS rebinding). The sandbox always denies writes to `~/.mobius` (trust file included) and the toolchain folders whatever `Fs` grants, and denies `/proc/self/mem`. This is what limits approved native crates, which are safe Rust but can still call Rust's `std::fs`, `std::net`, `std::env` or `std::process` (§16, §22).
- Failing closed: if the sandbox cannot be applied (old kernel without Landlock, seccomp blocked, unsupported OS), the program refuses to run (E1710). Running unsandboxed (`--no-sandbox` for `mobius run`/`test`, `MOBIUS_NO_SANDBOX=1` for a built binary) or without an available sandbox is allowed only when the trust file permits it for the project (`[project."<path>"] allowOff = true`, `allowNoSandbox = true`), checked by the binary at startup (E1709). A built binary's trust key is its project's resolved path, recorded at build time; at startup the binary checks that its own resolved location is inside that project's `target/`, and otherwise gets no per-project trust. Capabilities remain the primary mechanism.
- `mobius build`, `mobius check`, `mobius mcp` and the eval harness themselves run sandboxed (read the project, write only `target/`, no network except `mobius deps fetch`).
- TLS, crypto and randomness are built into std and the runtime. The runtime and std are Rust, with one exception: `aws-lc-rs` (with `aws-lc-sys`), a crate that builds C and assembly (its C core, AWS-LC, has FIPS 140-3 validation; Mobius does not build the FIPS variant), is the `rustls` crypto provider and is used only under `rustls`; `std.crypto` stays pure Rust (RustCrypto crates) and is not the TLS provider. It is the only C-backed crate allowed anywhere in the build; the platform's standard system library (libc / libSystem / the Windows system DLLs) and the OS syscall layer are linked as usual. Pinned: `rustls` with `default-features = false` and the `aws-lc-rs` provider (no `ring`); `aws-lc-rs` with `default-features = false` and only the features `rustls` needs (no `fips`, no `bindgen`), with `aws-lc-rs` and `aws-lc-sys` pinned to an exact version and checksum in the runtime lockfile (`Cargo.lock`), and no `asm` features on `sha2`, `sha1` or `md-5`. The allowlist of C-backed crates (`runtime-c-allowlist.toml`, planned: created with the M2 TLS work, not yet in the repo) names exactly these two crates. `ring` must not appear anywhere in `Cargo.lock`, transitively included. A CI gate (planned, with the same M2 work) runs the E1712 scan and a `cargo tree` check over every crate in the root `Cargo.lock` (the whole workspace, compiler included, with normal, build- and dev-dependencies); it fails on any crate that builds non-Rust code and is not on the allowlist, on any `ring` entry, on `cc`, `cmake` or `bindgen` anywhere except as build-dependencies of `aws-lc-sys` (they are never a route for another crate to compile C), and on any allowlisted crate whose version or checksum differs from the pin. Changing the allowlist, the `aws-lc-rs`/`aws-lc-sys` entries in the runtime lockfile, the CI workflows (`.github/workflows/`) or the E1712 scanner source (`crates/mobius-native-check/`, planned) needs the project owner's approval. `CODEOWNERS` names the owner for all of these paths; the approval is enforced when branch protection on `main` requires code-owner review, which the owner turns on. If std later gets its own lockfile, it needs the same `CODEOWNERS` line. E1712 is unchanged for user code and native packages: the allowlist applies only to the runtime's own dependency graph. A CI test builds a native package whose crate depends on `aws-lc-rs` (directly and through a transitive dependency) and checks that it fails with E1712; a second test covers feature unification: a native crate that depends on `rustls` with `default-features = false` is built alongside the runtime, and the test checks that `aws-lc-rs` and `aws-lc-sys` do not appear in the native package's resolved tree. The runtime's lockfile and each native package's lockfile are resolved and built as separate graphs, so a runtime feature never reaches a native package. SQLite and OS bindings are not covered by this decision; each needs its own owner decision before any C-backed crate for it is allowed. `core::arch` intrinsics are allowed in the runtime and std (they are not `asm!`; AES-NI and CLMUL keep `std.crypto` AES-GCM constant-time); they need `unsafe`, so `#![forbid(unsafe_code)]` native crates never use them. TLS [Later, with `Net`] is reached only through `Net` (`net.tls`, the `std.http` https client); `net.only` checks apply to the TLS host too. `Random` [M2] is the only source of OS entropy for Mobius code (the runtime reads it from the OS); `SeededRng` is a separate type that needs no capability and that no crypto API accepts. Native code gets no OS entropy in practice: stable Rust std has no public RNG, and the `getrandom` crate needs `extern`, banned by E1712. `std.crypto` [M2] is pure computation and needs no capability (§18).
- [M2] The runtime ships prebuilt with the `mobius` toolchain. The M1 compiler builds and links programs as described in §19. Compiling and running Mobius code needs no C compiler, and Mobius code never passes through one (native packages need the Rust toolchain, not C). Linking programs still needs a system linker: on Linux it is typically reached through the `cc` driver, and on macOS it comes from the Xcode command line tools. A C compiler is needed only to build Mobius itself, because the runtime uses `aws-lc-rs`.
- `print(s)` / `eprint(s)` are ambient for convenience; all other I/O goes through `caps.stdio`.
- Tests receive capabilities via `test` blocks' `caps` binding (§17).

Known gaps in the M1 checker:
- Capabilities, `Caps`, `File`, `Reader` and `Writer` are typed: each fits only itself (E0401 otherwise, casts included), `caps.<field>` has the capability's type, `fs.subdir`/`fs.readOnly` return `Fs`, `fs.open`/`fs.create` return `File` in an error union, `stdio.stdout`/`stderr`/`stdin` return `Writer`/`Reader`, and a method or field the §18 summary does not list on `Fs`, `Env`, `Clock`, `Stdio`, `File` or `Caps` is E0308, also through a borrow (`(&clock).get("HOME")`). Where one of these types is expected, a value whose type the checker cannot resolve is refused by the check (E0401) or by the build (E1805, §19). An annotation can supply missing type information where the checker accepts it, but an annotated binding still fails if its initializer has to fit a capability or handle type and remains unknown. A diverging expression written in place (`todo()`, `return`) still fits.
- E1001 covers every use of a std capability type name as a value, not only literals and calls: `Fs.readToString(...)`, a bare `Fs`, and `fs.Fs {}` through `import std.fs`. It also covers `File`, `Reader` and `Writer`, which only a capability hands out. Names are resolved first: a package type, import or generic parameter named `Fs` is not the capability.
- The std I/O modules (`std.fs`, `std.io`, `std.env`, `std.time`) export only their types, so `fs.readToString(...)` through `import std.fs` (no local `fs` in scope) is E0308.
- A `const` whose type or value holds a capability or `Caps` (also inside `Option`, a list, or a struct field) is E1403, since a const is evaluated at comptime.
- A default argument whose value (outside a lambda in it) holds a capability is E0307, the code §3 names for this rule.
- Not checked: the methods of `Spawn`, `Exec`, `Random`, `Net`, `Reader` and `Writer` (M2 and later, or not in the §18 summary). Their results have no known type, so they never stand in for a capability.
- Where a capability can live: Mobius has no module-level variables, only `const`s, which cannot hold one (E1403). Sending a capability to another process is allowed by design (above: capabilities may be sent in messages); E0704 is only for non-sendable messages (M2). A lambda, escaping or not, may capture a capability by design: a capture is one of the ways §3.1 lets a function receive one.
- A type parameter is its own type inside the function that declares it. It fits only itself (`T` is distinct from `U`, `Option<T>` and `Env`). An `if` or `match` whose arms are `T` and another type is a mismatch. Assignment is checked against the binding's type.
- Type information flows through `Option<T>` payloads, `unwrap`/`expect`/`unwrapOr`/`x!`, zero-argument implicit `clone`, list elements and `for` over a list, `first`/`last`/`get`, `Map.get`, `break` values of a `loop` (joined like `if` arms), fields of a generic struct instance (`b.v` on `Box<T>`), and `fn(..) T` calls.
- For cross-module generic struct instances the checker supports, written type arguments resolve at the use site. The checker resolves field types in the struct’s declaring module, substitutes the type arguments, and checks field visibility against that module. Native lowering supports only non-generic structs (§19).
- Std methods are typed from the receiver and their lambda: on a list, `filter`, `sorted`, `sortedBy`, `reversed`, `dedup`, `take`, `skip`, `iter` and the adapters `copied`, `cloned`, `collect` keep the element type, `map` takes the lambda's result, `find` gives `Option<T>`. On `Option<T>`, `map`, `andThen`, `unwrapOrElse`, `filter` and `okOr` follow the receiver or callback. On `Map<K, V>`, `keys` and `values` give lists.
- A written shared `&List<T>` parameter can supply the method receiver type. For a single-name `var` parameter without a default, the checker accepts no rebinds or plain outer-block rebinds from unshadowed immutable parameters of the same supported written type (§4.8). Exclusive borrows, nested writes, local or opaque assignment sources, and unproved list shapes retain fallback.
- A resolved list or iterator `fold` takes its result type from the resolved seed slot. A known callback signature must match `fn(Accumulator, I) Accumulator` (§4.8) across the supported positional, named, and empty-spread forms (§4.8).
- For resolved standard iterator items, `enumerate()` preserves the original item alongside a copyable `i64` index, and `zip` preserves each input’s item in a separate slot. Tuple patterns project these slots through nested patterns and wildcards (§5.1, §7.7).
- An unknown value gives E0401 wherever `T` or a type built from it is required (a binding, an assignment, a struct literal field, `Some(..)`, an argument, an `if`/`match` arm, a list literal). A binding annotation cannot make an initializer of unknown type fit.
- At a call, `T` is the one known type of every argument passed for a bare `T` (`let fs: Fs = id(caps.fs)`); it never comes from the expected type, so a call with an untyped argument or with none (`let fs: Fs = forge()`) leaves the result unknown and is E0401 where a capability is expected. Two lists fit when their elements do.

---

## 11. Panics [M1 for main; M2 for processes]

`panic("msg")`, failed `!` unwraps, overflow, out-of-bounds, and division by zero panic. A panic terminates **only the current process**: no unwinding, no destructors, no defers; the process arena is freed; linked processes and monitors receive the exit reason (§12). A panic in `main`'s process prints the message and location to stderr and exits with code 101. Panics cannot be caught.

---

## 12. Processes [M2]

Erlang-style processes with typed mailboxes. v1 runs each process on an OS thread; a green scheduler with compiler-inserted yield points comes later with the same API. There is no `async`/`await`.

### 12.1 Spawning and messaging
Each process has one message type (an enum). A process body is a function taking an `Inbox<M>` plus any moved-in arguments.
```
enum CounterMsg { Inc(by: i64), Get(reply: Pid<i64>), Stop }

fn counter(inbox: Inbox<CounterMsg>, start: i64) void {
    var n = start
    for msg in inbox {                     // blocks on receive; ends when inbox closes
        match msg {
            Inc(by) => { n += by },
            Get(reply) => reply.send(n) catch e => eprint("reply failed: ${e:?}"),
            Stop => return,
        }
    }
}

pub fn main(caps: Caps) !void {
    let pid = caps.spawn.start(counter, start: 0)     // Pid<CounterMsg>
    try pid.send(Inc(5))
    let r = caps.spawn.replyBox<i64>()            // one-shot inbox for the reply
    try pid.send(Get(r.pid))
    print("${try r.recv(timeout: 1.seconds)}")
}
```
- `Pid<M>` (declared `Pid<M: Sendable>`) is a copy handle. `send` moves the message, never blocks, and returns `SendError!void` with `error SendError { Dead, MailboxFull }`: `Dead` if the process has ended, `MailboxFull` if its mailbox is full. Mailboxes are bounded (default 1024 messages and 8 MiB, set per spawn with `mailbox: n, mailboxBytes: b`) and never grow past it: `send` returns `MailboxFull` when a message would exceed either budget, so a flood cannot push the receiver over its memory limit. A non-Sendable `M` in `Pid<M>` is E0704.
- Messages and spawn arguments must be **sendable**: owned and containing no borrows (E0704). There is no unchecked send. Ownership moves to the receiver's arena (deep copy into the receiver's allocator at the boundary; implementation detail).
- Resource limits [M2]: `spawn.start` and `supervisor.child` accept `limits: Limits { memory: 64.mib, cpu: 2.seconds }`, where `struct Limits { memory: Size, cpu: Option<Duration> }` (memory is the process's arena plus its mailbox contents; cpu is CPU time, including runtime time spent copying messages into its mailbox). `cpu: None` means no CPU limit. The root process defaults to `Limits { memory: 1.gib, cpu: None }`, overridable per project in the trust file (`limits`, §16). A process exceeding a limit is killed with `ExitReason.Killed`, and its supervisor or monitor decides what happens next. Children default to their parent's limits. The runtime also sets OS rlimits (address space, thread count) from the root caps, so native-crate and `std::thread` allocations are covered too; such an allocation is not tied to one Mobius process, so going over the OS `RLIMIT_AS` aborts the whole program, not just the calling process; this is an OS-level abort (the allocator fails and the process aborts), not the exit 101 below. Root-wide caps bound the whole program: total memory (default 4 GiB), live processes (default 10,000) and OS threads (default 256, including `exec` children); exceeding the process or thread cap makes `spawn.start`/`exec.run` return an error rather than killing anyone, while a process allocation that would exceed the total memory cap kills only that process (the one whose allocation crossed the cap, not the largest) with `ExitReason.Killed`, as the per-process limit does (only a runtime-internal allocation over the total memory cap aborts the whole program). If the root is killed by any limit (the total memory cap or its own `Limits`), it has no supervisor, so the whole program ends: the runtime prints the limit that was hit to stderr and exits 101, as for a panic in `main`. The runtime counts its own threads and `exec` children against the thread cap; `RLIMIT_NPROC` is only a backstop (on Linux it counts all of the user's processes). All defaults are overridable per project in the trust file.
- `inbox.recv() M`, `inbox.recv(timeout: d) TimeoutError!M`, `for msg in inbox`.

### 12.2 Links, monitors, exit signals
- `caps.spawn.startLinked(f, ...)`: if either process dies abnormally (panic or error return from the body), the other is killed, unless it traps exits.
- `caps.spawn.monitor(pid, reason => MyMsg.WorkerDown(reason))`: when `pid` ends, the mapping function's result is delivered into the monitoring process's own typed mailbox. This keeps one message type per process.
- `ExitReason = enum { Normal, Panic(msg: String), Error(desc: String), Killed }`.
- `pid.kill()`.

### 12.3 Supervisors
`std.process.Supervisor` restarts children per strategy (`OneForOne`, `OneForAll`, `RestForOne`) with intensity limits (`maxRestarts` in `period`). A restarted child gets a new `Pid`; a send that races a restart returns `SendError.Dead`, so senders look the child up again (`sup.pid("counter")`).
```
let sup = caps.spawn.supervisor(strategy: OneForOne, maxRestarts: 3, period: 5.seconds)
sup.child("counter", counter, start: 0)         // same (fn, args) form as spawn.start
```

### 12.4 Determinism [M2]
Deterministic simulation testing (§17): a test can run every process on one seeded scheduler with a fake `Clock` and seeded `Random`, so interleavings, timeouts and random choices replay exactly.

### 12.5 Live upgrades [Later]
A running program can be upgraded to a new build without stopping: each supervisor restarts its children, one at a time per its strategy, running the new build's code.
- Trigger and delivery: only `mobius upgrade`, run as the same OS user on the same machine, can start an upgrade; it talks to the program over a local socket the runtime creates in `target/` with mode 0600, checks the peer's uid, and has no network form. It hands over a build that `mobius build` produced from the same approved project path (the trust key, §16), never a file path chosen by the program or a remote party. The runtime opens the build once and hashes it: on Linux and FreeBSD it execs that same descriptor (`fexecve`); on macOS and Windows it copies it into a file created with `O_EXCL` (or `CREATE_NEW`) in a fresh runtime-private directory outside `target/` (mode 0700, or on Windows an ACL restricted to the user), with no rename, re-hashes the copy and execs it by path, and the sandbox allows exec only from that directory. The hash `mobius build` records, kept next to the trust file, is only a consistency check; authority is the trust file, re-read at that moment, plus E1714: an upgrade is refused if the new build's lock hashes or native approvals differ from the running one's.
- Mapping the code: the new build runs as a fresh OS process started by the runtime, sandboxed from its first constructor like any binary (§10); process state is handed across as messages through `migrate`, so the running sandbox never maps new executable pages.
- Handles across the upgrade: capability, `Pid` and `Inbox` values in state or queued messages are carried over by the runtime unchanged by identity, and `Pid`s stay valid in the new OS process. `migrate` receives them as opaque values it can only move, never build, inspect, invoke, or pass to a derived `Clone`/`Eq`/`Hash`/`Debug` of `prev.State`, so E0304 is unchanged (they are not capabilities inside `migrate`); a `Pid<M>` may move only into a field of the same type, a capability only into a field of the same kind and still goes through the E1714 check, and a new field of these types is filled from the new build's process arguments instead.
- State: a process that keeps state across the upgrade defines `pure fn migrate(old: prev.State) State effects(panic)`, typed against the previous build's state type (`prev` names it); a missing `migrate` is E1803 and a panicking one aborts the upgrade, leaving the old build running. A process whose message type changed must provide `migrate` for queued messages too (`pure fn migrateMsg(old: prev.Msg) Option<Msg>`, `None` drops the message) or it is restarted fresh, not upgraded (E1803 if it also keeps state).
- No new authority: the new build must pass `mobius check` and may not gain a capability, where "gains" means any capability kind or grant (path, host, port, env name, `Exec` program) not held by the running program after all runtime narrowing, as well as higher root caps, `Limits` or a looser sandbox (E1714).
- Only a full Mobius build of the same package can be loaded this way: there is no `eval`, plugin, `dlopen` or other way to load arbitrary code into a running program.

---

## 13. Generics [M2]

```
fn max<T: Ord>(a: T, b: T) T = if a > b { a } else { b }
struct Pair<A, B> { first: A, second: B }
impl<T: Display> Display for List<T> { ... }
max(3, 7)                                   // ✓ copy values
max("a".toString(), "b".toString())         // ✓ owned Strings
max<&str>("a", "b")                         // ✗ E1302 borrow-carrying type argument
let p: Pair<&str, i64> = ...                // ✗ E0703
```
- Every type parameter carries an implicit **no-borrow** bound: a type argument may not be a borrow or borrow-carrying type (§7.2): E0703 for a generic struct or enum, E1302 for a generic function. The single exception is the item type of the built-in std iterator types (`Iter<&T>`, §7.7), which are themselves non-escapable. This keeps borrows out of generic containers (`List<&User>` is an error). Workarounds: store indexes or `Id<T>` handles, clone into owned values, or write a non-generic function that takes borrows (`fn longerName(a: &User, b: &User) bool`).
- Type parameters are checked at the definition against their bounds: using a method not provided by the bounds is E1301 (no post-instantiation errors).
- Monomorphized. Layout sharing of instantiations with identical layout [M3].
- Type arguments are usually inferred; write them explicitly as `max<i32>(a, b)` (§2.2).
- `dyn Trait` for runtime dispatch (§6.4).
- `comptime` parameters: `fn zeros(comptime n: i64) [n]f64`.

---

## 14. comptime [M3; `const` evaluation of literals and arithmetic: M1]

- `const NAME = expr` and `comptime { ... }` blocks evaluate at compile time. In `const NAME: T = expr`, the value must have type `T` (E0401).
- `comptime` parameters must be known at compile time and may be types (`comptime T: type`) or values.
- In a `comptime` block, a local variable may be a generic argument only when an earlier `let name = literal` in the same block gives it an integer, `bool`, `char` or `f64` literal of the parameter's type and in its range; it fills a `comptime` value parameter of a declared generic type written in the type annotation of a `let` or `var` in that block; and no other declaration in scope uses its name or the name of that type. Without an annotation an integer literal is an `i64`. Other local variables, and any local variable as a generic argument of a call, are refused (E0315). A `const`, an imported name or a `comptime` parameter is refused too where a `let` or `var` in the block has the same name.
- Comptime code may call only `pure fn`s (§3.1), of any effect set, so it does no I/O and uses no capabilities, native-package calls or process operations (E1403). Evaluation has a step limit (default 10,000,000 steps) and a memory cap (default 256 MiB); E1402 when either is exceeded. "No I/O" also means comptime code cannot embed or import files or read environment variables.
- Comptime reflection (the only reflection): `@typeInfo(T)` returns field/case descriptions; there is no runtime reflection.
- Code generation: a comptime function may return a type or functions. `@derive(Debug, Eq, Hash, Clone)` on a struct/enum calls std comptime derive functions. Derive treats capability, `Pid` and `Inbox` fields as the copy handles they are (the §3.1 exemption): `Clone` copies the handle, `Eq`/`Hash` use its identity (the hash is deterministic per run seed), and `Debug` prints only the kind (`Fs(..)`, `Pid(#3)`), never paths or grants; the `#n` is stable only in deterministic tests, so outside them `Debug` prints `Pid(..)` and `assertSnapshot` of a value holding a `Pid` stays stable. No macros.
```
const TABLE: [256]u8 = comptime crcTable()
@derive(Debug, Eq, Hash)
struct Point { x: i32, y: i32 }
```

---

## 15. Modules and packages [M1]

- One file = one module; module name = file name (`users.mob` → `users`). A directory = a package.
- `import std.json` makes `json` available; `import app.users as u` renames. Items: `json.parse(...)`. Selective import is not provided (one way).
- Import cycles between modules of the same package are allowed; between packages are E1501.
- Visibility: private (module) by default; `pub(pkg)` visible within the package; `pub` visible to dependents.
- Project manifest `mobius.toml`:
```
[package]
name = "app"
version = "0.1.0"
edition = "0.x"
[dependencies]
http = { git = "https://github.com/x/http.mob", tag = "v0.3.0" }
sqlite = { git = "https://github.com/x/sqlite.mob", tag = "v1.2.0" }   # a native package (§16)
```
- `mobius.lock` pins each dependency's exact commit **and** a content hash of its source tree (and, for Rust crates, the crates.io checksum). A fetched dependency whose hash differs from the lock fails closed (E1503). No hosted registry for Mobius packages.
- No build scripts: nothing runs at install, fetch or build time except comptime (§14), which has no I/O. A Rust crate anywhere in a native package's tree that has a `build.rs` or is a procedural macro is rejected (E1702).
- Builds are reproducible: the same sources, lock and toolchain version produce bit-identical output (no timestamps, absolute paths or randomness in artefacts).
- `mobius audit` [M2] checks every locked Mobius package and Rust crate against an advisory database (OSV) and exits 1 on a known vulnerability.
- Entry point: `src/main.mob` with `pub fn main`. Package root is `src/`.
- Import errors: a path that names neither a std module (§18) nor a module of the package is E1504 (importing a package rather than one of its modules included); a file name that is not an identifier, is a keyword, or differs only in case from another module of its package is E1506; importing a module twice (under any names) or a module importing itself is E1507. Naming an item, field or method that its visibility hides is E1505; `alias.name` where the module has no such item is E0308, and a module name used as a value is E0308.
- Packages are directories: `src/` is the package named in `mobius.toml`, and each subdirectory is its own package named by its path (`src/net/http.mob` is module `http` of package `app.net`, imported as `app.net.http`). `pub(pkg)` is per directory, so a parent and child directory are different packages. Directory names follow the module-name rule (E1506).
- A struct literal of another module's struct needs every field visible to the importer (E1505). Defaults and `...old` spreads do not fill hidden fields from outside the module; such a struct is built through a function its module exports.
- A type in an item's signature must be at least as visible as the item (E1508): a `pub fn` may not take or return a private or `pub(pkg)` type, a `pub` field may not have a private type, and a `pub` enum case may not carry one. Otherwise importers could hold values of a type they cannot name.
- Member visibility is checked on the receiver's type. A binding that borrows a local (`let r = &p`), a parameter of type `&T`/`&mut T`, a `for` binding over a typed collection (`List<T>`, `[]T`, `[N]T`, a list literal, a range, or a std method result such as `xs.iter()`, `text.lines()` or `text.chars()`), the keys or values of a `Map<K, V>` (`keys()`, `values()`), the payload of an `Option` element result (`first()`, `get(i)`) through `x!`, `if let Some(p)` or a match arm, the elements of `xs.map(f)` (from `f`'s body), a field of a known struct (its written type), and a local bound from a std method with a known result (`toString`, `len`, `clone`, ...) count as having that type, and a std receiver never meets a struct's members. A type counts as std only when its name resolves to the std type: a package or imported type with a std name (a struct `Map`, `List`, `Iter` or `String`), a type alias or a generic parameter does not. When the type is still unknown, visibility is checked by name across the package's structs: the access is refused (E1505) if any candidate hides the member from here, even when another struct has a visible member of that name; annotate the binding (`let p: m.P = ...`). A field read's copy fact comes from the receiver's struct when known, and otherwise from the candidates only when they all agree.
- A lambda parameter uses the declaration of its written type or the type supplied by the expected function signature, including `fn(&T)` and `fn(&mut T)`. Supported positional callbacks on resolved standard lists, sets, options and iterators use checked element or payload evidence. A resolved Set supplies its element declaration to supported callbacks, including grouped `reduce` callbacks and `iter().filter(...)`. For callback parameter checking, a resolved collection `reduce` recognizes `callback:`, and a resolved collection or iterator `filter` recognizes `pred:`. A resolved list or iterator `fold` can identify `init:` and `callback:` in either named order or after a positional seed. Literal empty-list spreads contribute no slots to these calls. Invalid labels, duplicate slots, opaque or nonempty spreads, and unsupported signatures retain the unresolved fallback for omitted parameter annotations. The checked result and iterator ownership rules still require their documented call shapes. The callback retains each proven reference access mode. A shared parameter copies and cannot be written through or used to move out a non-copy field. An exclusive reference allows mutable access. Passing the exclusive reference itself by value moves the reference. Passing a tuple slot view to a reference parameter reborrows it with the access allowed by the tuple and the slot. Immutable aliases retain the receiver and access of the binding they name. A callback tuple pattern over a checked borrowed item copies copyable slots and binds non-copy slots as views. Wildcards leave slots unused. Destructuring a struct through a view still requires copyable fields, and a view cannot supply an owned whole value. The checker does not yet report all such uses of callback parameters without a written type ([#153](https://github.com/ericsssan/mobius/issues/153)). An owned tuple item can transfer ownership of its non-copy components. A nested lambda resolves its parameters and captures in their lexical scopes. Iterator adapters retain the applicable input loans through their result’s last use (§7.1–7.4).
- Method lookup uses a generic receiver’s bounds when every written bound resolves to a visible, non-generic trait and exactly one bound declares the method. A valid signature and compatible receiver access are required to check reference arguments. For a concrete struct, method visibility and reference argument checks also use an explicit borrow of a visible field with a resolved type and sufficient access, or a rebindable reference alias whose initializer identifies the receiver and whose name has no assignments in the enclosing function. Unresolved or ambiguous receivers keep the existing fallback. Result types and loans follow the inference and borrowing rules in §4.8 and §7.3–7.4.
- Known gaps in the M1 checker:
  - For a receiver of unknown type, the visibility and copy results depend on which struct names other modules of the package declare, so adding a struct elsewhere can change them; annotating the binding avoids this. When the candidates disagree on whether the field copies, nothing is assumed, so reading it through a borrow is E0702.
  - Receivers still checked by name (the strict fallback): results of user methods whose types the checker has not resolved (§4.8), pairs from iterating a `Map` directly, unresolved `flatMap` and `filterMap` results, and results of other std methods outside the lists the checker knows, `Option` payloads without checked storage evidence, and unannotated lambda parameters when the callback signature or the receiver’s element type is unresolved. Unsupported adapter arities, unresolved argument slots, and user types that shadow standard collections do not supply standard callback parameter evidence.
  - Dependencies in `mobius.toml` are not fetched or resolved, so an import of a dependency's module is E1504, and E1503 is not emitted.
  - `mobius check` does not require the entry point (`src/main.mob` with `pub fn main`); a library package has none, and the spec does not say how one is declared.
  - Items of std modules (`json.parse`) are not resolved or typed yet.

---

## 16. Native code [M2]

Mobius has no `unsafe`, raw pointers, pointer casts or foreign-function declarations. Low-level code lives in two places, both written in Rust:
1. The **standard library and runtime**, shipped with the toolchain.
2. **Native packages**: a Mobius package whose `native/` directory is a Rust crate with `#![forbid(unsafe_code)]` at its root (checked by the build; E1704 if missing; this forbids `unsafe` in that crate only, not ambient OS access via Rust's std nor `unsafe` in its dependencies; foreign code is banned separately, below) plus `native.mob`, a declared interface of ordinary safe Mobius signatures without bodies (`pub fn open(fs: Fs, path: &str) DbError!Db`); body-less functions are allowed only there. The build checks that the crate exports exactly these signatures with matching types (E1705). By convention a native function that does I/O takes the matching capability, so callers see the effect; the compiler cannot verify what the Rust code does, which is why programs run under the OS sandbox unless the user opts out and the trust file allows it (§10).

Trust:
- Every native package, and every Rust crate in its dependency tree, must be approved, with a content hash, in a **trust file outside the project** (this includes path and git dependencies of crates): `~/.mobius/trust.toml`, or a CI policy file passed with `--trust FILE` (kept outside the repository: a CI secret, protected variable or separate repo). A repository cannot grant itself trust: `--trust` naming a path inside the project tree is refused (E1708), and a trust file found inside the tree is ignored. The trust file is found from the home directory given by `getpwuid` (never `$HOME`), opened with `O_NOFOLLOW` and checked with `fstat` on the open file; a symlinked `~/.mobius` is rejected. It must be owned by the user, not group- or world-writable, and resolve (after symlinks) outside the project tree even if `$HOME` points into it; otherwise it is ignored with an error (E1711).
- Entries are keyed by git URL plus commit (`{ git = "...", commit = "3f9c2e1a7b..." }`) or by crates.io name, version and checksum. A changed commit, version or checksum needs a new approval. Any mismatch between lock, resolved graph and trust file fails closed (E1701); the toolchain never rewrites the lock or trust file to make them agree.
- `mobius check` lists every approved crate that contains `unsafe` (in the crate itself, not counting its dependencies, which are listed separately). Only the Rust standard library's own `unsafe` is trusted by default.
- Project identity: per-project entries (`allowOff`, `allowSkip`, `limits`) are keyed by the project's canonical on-disk path on that machine (realpath, with the on-disk case on case-insensitive filesystems), resolved once at startup and then used only through the opened directory handle, optionally with the expected git URL as an advisory second check. The resolved path is the only trust key: whoever can write that path is trusted, and a clone elsewhere gets no trust.
- Native builds are done by `mobius` itself, never by cargo with project configuration: every `.cargo/config.toml` is ignored, rustc flags are fixed, approved crates get no `--cap-lints`, and `#![forbid(unsafe_code)]` is verified on every crate that is not explicitly listed as containing `unsafe`. A source scan of every crate in the tree, run after macro expansion, rejects `include_bytes!`, `include_str!`, `env!`, `option_env!`, `asm!`, `global_asm!`, `#[link]`, `#[link_section]`, `#[export_name]`, `#[no_mangle]`, `extern` blocks and source files in any compiled or assembled language other than Rust (E1712). Constructors are thereby impossible: `.init_array` entries need `#[link_section]` (E1712) and the `ctor` crate is a procedural macro (E1702). Procedural-macro crates are banned (E1702), so expansion runs only std's built-in macros and `macro_rules!`. rustc and the linker run in a build sandbox: sources read-only, no network, no home directory.
- An approved native crate is trusted code: these checks narrow what it can do at build time and the OS sandbox at run time, but within the program's grant it can do anything.
- No foreign code: no foreign imports or linking; no crate anywhere in a native package's tree may contain `#[link]`, `extern` blocks or source files in any compiled or assembled language other than Rust (E1712, no exemption); pure-Rust replacements are the only route. Native packages never need crypto, TLS or `getrandom` crates: std provides TLS (through `Net`), crypto (`std.crypto`) and randomness (through `Random`).

```
# ~/.mobius/trust.toml
[[native]]
git = "https://github.com/x/sqlite.mob"
commit = "3f9c2e1a7b..."
[[crate]]
name = "rusqlite"
version = "0.32.1"
checksum = "sha256:..."
[project."/home/ada/src/app"]                  # absolute, symlink-resolved path
git = "https://github.com/x/app.mob"            # optional second check
allowSkip = ["slow network test"]
allowOff = false                                # sandbox may not be disabled
allowNoSandbox = false                          # may not run where no sandbox is available
limits = { memory = "4.gib", cpu = "10.minutes" }   # root Limits, written as in code
caps = { memory = "8.gib", processes = 20000, threads = 512 }
```

---

## 17. Testing [M1; simulation M2; property and snapshot tests M3]

```
test "area of unit circle" {
    assert(area(&Circle(1.0)) > 3.14)
    assert((area(&Rect(2.0, 3.0)) - 6.0).abs() < 1e-9)   // no assertEq on floats
}
test "reads config" {
    let text = try caps.fs.readToString("testdata/c.json")   // `caps` is in scope in tests
    assertEq(text.len(), 42)
}
```
- `test` blocks are module items, compiled only by `mobius test`; they may access private items of their module.
- A test body behaves like `fn() !void` with `caps: Caps` in scope (fs is confined to the package root). The root is resolved once at startup (following a symlinked package root) and its directory handle is then the root. Paths are resolved TOCTOU-safely: each component is opened relative to its parent directory handle with `openat` and `O_NOFOLLOW`, so any symlink inside the root and any `..` component fail with `FsError.PermissionDenied`; a path string is never checked and then reopened. Before the walk the path is normalised: `.` components are removed, repeated separators collapse (`a//b` is `a/b`), and a trailing `/` is ignored, except that `file.txt/` naming a regular file is an error (`FsError.NotADirectory`). The empty path and absolute paths are rejected (`FsError.PermissionDenied`); `..` is still rejected.
- `skip("reason")` ends a test as skipped. Tests cannot be skipped silently: `mobius test` exits 1 when any test is skipped unless the trust file's `[project."<path>"] allowSkip` lists it (§16) (E1707).
- A test fails if it panics or returns an error. `assertEq(a, b)` requires `Eq`. Floats support `==` with IEEE-754 semantics but do not implement `Eq` (NaN), so they cannot be `assertEq` arguments or map keys; compare with a tolerance.
- `mobius test [filter]` runs tests whose name contains `filter`; each test runs in its own process, with a time limit of 60 s by default (`--timeout <seconds>`), and a test that exceeds it is killed and fails.
- Test names are unique in a package (E1807).
- M1 `mobius test [--release] [--timeout <seconds>] [filter]` (package in the current directory; no directory argument): checks the package and runs nothing unless the check reports no errors; then builds each selected test with the M1 code generator (§19) into its own executable in a fresh directory `target/test/run-<pid>-<time>/` that is removed when the run ends (a test needs no `main`), runs each with the package root as its working directory and stdin closed, prints `ok`, `FAILED` or `skipped` for each test as it finishes, then the output of every test that did not pass, and exits 1 when any test fails or is skipped. If a selected test does not build, no test runs. `--release` builds the tests as a release build. A test over its time limit is reported as `FAILED (timed out after N s)`; on Unix each test runs in its own process group and the whole group is killed. A run interrupted before it removes its directory (Ctrl-C) is cleaned up by the next run, which removes every `run-<pid>-*` directory whose process no longer exists. Each test's stdout and stderr are each kept up to 1 MiB, then marked `[output truncated at 1 MiB]`; control characters in printed output are shown as `?`. A filter that matches no test exits 1 with a message; a package with no tests and no filter exits 0 with a warning. Known gaps:
  - `allowSkip` is not read (the trust file arrives in M2), so every skipped test fails the run with E1707.
  - `caps.fs` path methods fail the build with E1805, as in `mobius build` (§19): the confined test root above is enforced only from M2. `caps.env` and `caps.stdio` are the process's own, as for `main`.
  - `assertEq` compiles for integers, `bool` and strings; on other types it fails the build with E1805. The checker does not yet enforce the `Eq` requirement for floats; the code generator rejects them (E1805).
  - Deterministic (M2) and property (M3) tests fail the build with E1805 naming the feature when selected; `--seeds`, `--seed`, `--cases` and `--update-snapshots` are usage errors.
  - Nothing is sandboxed before M2 (§10); `--no-sandbox` is accepted and changes nothing.
- `mobius test --json` writes one JSON document with every result instead of the human report (§20.3).
- [M3] Contracts: `requires expr` / `ensures expr` (with `result` bound in `ensures`) checked in debug builds; they may call only `pure` functions (§3.1).
- [M2] Deterministic simulation: `test "election" deterministic { ... }` swaps in a single-threaded scheduler that picks the next runnable process from a seeded PRNG, a fake `caps.clock` whose time advances only when every process is blocked or sleeping (so `recv(timeout:)` and sleeps cost no real time), and `caps.random` seeded from the same seed. `Net` and `Exec` are unavailable in such a test (E1004). `Fs` and `Env` stay real (confined as above), so a replay is exact only while the files the test reads are unchanged; the failure report includes a hash of every file the test read, and a replay with different contents warns (W1801). `mobius test --seeds N` runs each deterministic test with N seeds. A failure prints its seed and the command that replays it exactly (`mobius test "election" --seed 0x5eed1234`).
- [M3] Property tests: `test "sort is idempotent" for (xs: List<i32>, n: Percent) { ... }` runs the body on generated inputs (256 cases by default, `--cases N`); every type that is `Sendable` and owned has a built-in generator, refined types generate in range (§4.10). On failure the runner shrinks the input to a minimal counterexample and prints it (with `Secret`s redacted, §18) with the seed that replays it.
- [M3] Snapshot tests: `assertSnapshot("name", value)` compares `value`'s `Debug` form (with `Secret`s as `***`) with `snapshots/<module>/<test>/<name>.snap` in the package. `name` must match `[A-Za-z0-9_-]{1,64}` (E1804); the name, module path and test name are NFC-normalised, then mapped to file names injectively: every byte outside `[a-z0-9_-]` (uppercase and the escape `_` included) becomes `_` plus two lowercase hex digits, so no component can be `.`, `..`, contain a separator, or collide with another on a case-insensitive file system; an escaped component over 255 bytes is E1804. The runner, not the test, reads and writes these files, under the test-fs rules above: opened relative to the `snapshots/` directory handle with `O_NOFOLLOW` on each component, so a symlink anywhere fails. A missing or different snapshot fails; `mobius test --update-snapshots` writes the new ones for review in the diff.

---

## 18. Standard library summary [M1 core; rest per module]

| Module | Contents |
|---|---|
| `std.core` (prelude) | primitives, `String`, `List`, `Map`, `Set`, `print`, `panic`, `todo`, `unimplemented`, `assert`, `assertEq`, `skip`, built-in traits |
| `std.fs` [M1] | `Fs.open/create/readToString/writeString/listDir/remove`, `File.read/write/close` |
| `std.io` [M1] | `Reader`, `Writer`, `Stdio.stdout/stderr/stdin` |
| `std.env` [M1] | `Env.get(name) Option<String>`, `Env.args() List<String>` |
| `std.time` [M1] | `Clock.now()`, `Instant`, `Duration` (`5.seconds`, `200.millis`) |
| `std.json` [M1] | `json.parse(&str) JsonError!Value`, `json.stringify`, `Value` enum; typed decode with derive [M3] |
| `std.arena` [M1] | `Arena<T>`, `Id<T>` |
| `std.process` [M2] | `Inbox`, `Pid`, `Supervisor`, `ExitReason`, `Limits` |
| `std.secret` [M1] | `Secret<T>`: private field, hidden from `@typeInfo` and all comptime reflection; no `Display`; `Debug` (including a derived `Debug` on a containing struct) and `${s:?}` print `***`; that is formatting, not serialising. Derived `Clone`, `Eq` or `Hash` on a struct holding a `Secret` is E0414, and a `data struct` may not hold one. `Secret` is not `Clone`; Secrets are compared only in constant time (`==` on `Secret` is the constant-time compare; there is no other). Panic messages and stack output never include a `Secret` (the runtime redacts them). A `Secret` cannot exist at comptime (E0415). A serialiser (e.g. `json.stringify`) on a value containing a `Secret`, or a comptime derive that meets a hidden `Secret` field, is E0414, never a silent skip; zeroing on drop is best-effort: the runtime also zeroes the old bytes whenever it moves a `Secret` (including sends); read only via `s.reveal() &T`. Constructors: [M1] `Secret.new(value: T) Secret<T>` moves a value in; [M2] `Secret.fromBytes(b: List<u8>) Secret<List<u8>>` takes bytes (e.g. a key read from a file), copies them into a fresh allocation of exact size and zeroes all of `b`, spare capacity included, which `Secret.new` does not do. Neither reaches copies made before the call (a file read buffer, earlier reallocations of the list); those are not zeroed |
| `std.os` [M2] | `exec.run(program: &str, args: List<String>, env: Map<String, String> = {})` on an `Exec` capability (§10): an argument list, never a shell string; there is no shell API |
| `std.sql`, `std.html` [Later] | in std, SQL only via parameterised queries (`db.query("select * from u where id = ?", [id])`); HTML only via auto-escaping templates. No raw-string query or markup API |
| `std.random` [M2] | `random.int(range)`, `random.bytes(n)` on a `Random` capability (OS entropy); `SeededRng` (no capability, not accepted by `std.crypto`) |
| `std.crypto` [M2] | pure Rust (RustCrypto crates; not the TLS provider, which is `aws-lc-rs` under `rustls` only), no capability: hashing (SHA-2, SHA-3, BLAKE3), HMAC, AEAD (AES-GCM, ChaCha20-Poly1305), signatures (Ed25519, ECDSA P-256), key derivation (HKDF, Argon2), constant-time compare; keys are `Secret`, and key imports take `Secret` input (built with `Secret.fromBytes`, §18 `std.secret`), never plain bytes; key generation and nonce helpers take `Random` (`crypto.aead.key(random)`) |
| `std.http` [Later] | HTTP and HTTPS client over `Net`; TLS via `rustls` with the `aws-lc-rs` provider (§10) |

---

## 19. Toolchain [M1 unless noted]

One binary, `mobius`:
| Command | Purpose |
|---|---|
| `mobius build [--release] [--json]` | compile to a native executable via Cranelift into `target/` |
| `mobius run [--no-sandbox] [--watch] [--json] [-- args]` | build and run, in the OS sandbox (§10) [M2]; opting out needs the trust file. `--watch` [M2]: dev hot reload (below) |
| `mobius test [--release] [--timeout <seconds>] [--no-sandbox] [--json] [filter]` | build and run the tests of the package in the current directory (no directory argument), each in its own process with a time limit (§17); in the OS sandbox (§10) [M2] |
| `mobius check [<file|dir>] [--json] [--release]` | type/borrow check without codegen; a directory is a package (§15), and a lone file resolves only std imports; also lists approved crates containing `unsafe` (§16) |
| `mobius audit` [M2] | check locked packages and crates against OSV advisories |
| `mobius check --explain E0701` | long-form explanation of an error code (case-insensitive) |
| `mobius query type-at FILE:LINE:COL [--json]` / `defs NAME` / `callers NAME` | semantic queries (M1: `type-at`; rest M2) |
| `mobius rename FILE:LINE:COL NEW` [M2] | safe rename |
| `mobius fmt [--check]` [M3] | the one official formatter; it has no options and no config file, and its output is the only accepted layout: `mobius check` reports any file that differs as E1802 (fix-it: the formatted text). `mobius fmt` re-parses its output and refuses to write it unless the AST is identical to the input's |
| `mobius doc` [M2] | generate docs from `///` |
| `mobius deps fetch/update` [M2] | git-URL dependencies + lockfile |
| `mobius publish` [Later] | tag a release; compares the public API (items, signatures, effects, error sets, refined ranges, `Sendable`/copy status) with the last release and refuses a breaking change without a major version bump (E1801), listing each break; the baseline is the highest semver tag signed by a key listed in the trust file (dependencies are git URLs; there is no registry), never the local tree; with no key configured or no such tag it refuses, the first release needs an explicit `--first-release`, which refuses when the remote, or the local repo after fetching, has any semver tag, signed or not, so it cannot skip the API check, and there is no `--force` |
| `mobius mcp` [M3] | MCP server exposing check/query/rename |
| `mobius --version` | print version |

M1 `mobius query type-at FILE:LINE:COL` prints the type of the innermost expression or `let`/pattern binding whose span contains the position (1-based line and column, the column in Unicode scalar values, as in §20.2). A file under the `src/` of a directory with `mobius.toml` is checked as a module of that package, so its imports resolve; any other file is checked alone, resolving only std imports. The answer comes even when the module has type errors (they are listed in the JSON `diagnostics`); a module with syntax errors is not type checked, so the query lists them and fails with E1810, as it does for a position with no typed expression. Without `--json` the output is the type alone on stdout. `defs` and `callers` fail with E1811 until M2. Known gaps: an unsuffixed integer literal whose type comes only from context (a call argument) shows as `integer`; a method name in a call (`len` in `s.len()`) and operator tokens (`+`) have no type of their own, so a position on one answers with the smallest enclosing expression the checker typed, or fails with E1810 when there is none; function parameters, items and type names have no type of their own yet, and types the checker does not cover (§19 check gaps) are not reported.

Exit codes: 0 success, 1 diagnostics with errors, 2 usage error, 101 program panic, or the root process killed by a resource limit (the total memory cap or its own `Limits`, §12.1). A compiled program exits 0 when `main` returns normally; when `main` returns an error it prints the error's `Debug` form to stderr and exits 1.

Build modes: debug (default) and release; both trap on overflow and check bounds, and there is no fast mode that drops these checks. Code generation: the compiler's IR lowers to Cranelift IR; release builds use Cranelift's optimiser; linking uses the platform linker. Debug info mapping machine code to `.mob` sources is planned.

M1 code generator: `mobius build [<dir>]` checks the package and builds only when `mobius check` reports no errors; it then lowers the package to the compiler's IR (`mobius-ir`), generates native code with Cranelift (`mobius-codegen`, pure Rust) and links one executable, `target/<package name>`. No C source is compiled; `cc` is used only as the linker driver. The driver is `$MOBIUS_LINKER` if set, else `$CC`, else `cc`; when none can be run, the build says how to install one (macOS: `xcode-select --install`; Linux: `build-essential`, `gcc` or `clang`). The object file and executable are written under unique temporary names in `target/` and renamed into place; a failed build removes any older `target/<name>` so it cannot pass for the new one, and a build refuses to run when `target/`, `target/<name>` or `target/<name>.o` is a symbolic link. `mobius run [<dir>] [-- args]` builds the same way, runs the program and exits with its exit code (101 when the program is killed by a signal). The generated code calls only the platform C library (`write`, `malloc`, `open`, ...), which every program links anyway; the few run-time helpers it needs (panics, string building) are generated as Cranelift code, so the prebuilt Rust runtime is not needed until it lands with the sandbox and processes (M2). A package without `main` fails with E1806. Anything the code generator cannot compile yet fails the build with E1805 naming the construct; it never compiles it some other way. Behaviour of the M1 code generator:
- Supported: the integer types up to 64 bits (with the overflow, division, shift and conversion traps of §4.2), integer-backed distinct types (§4.7), `bool`, `&str` and `String`, non-generic structs (field defaults, `...old` spread, field assignment), non-generic enums and `Option<T>`, `match`, `if let` and `while let` with every pattern kind except tuple and slice patterns, error sets and error unions (`try`, `catch`, `x!`, `ok(..)`, `error.Case`, `match` on `ok`/`error`), `defer` and `errdefer` (including `errdefer |e|`), `if`, `while`, `loop` with `break` values, `for` over an integer range, functions with named and default arguments, methods taking `self` or `self: &Self`, associated functions, calls across modules of the package, `const` items, templates (`${x}` of integers, `bool` and strings; `${x:?}` also of structs, enums and errors), `print`/`eprint` (each writes the text and a newline), `panic`, `todo`, `unimplemented`, `assert`, string `len`, `isEmpty`, `toString`, `clone` and `==`/`!=`, and `toString` on integers and `bool`. Capabilities: `stdio.stdout()`/`stderr()` give a `Writer` whose `write(s)` writes the text and `print(s)` the text and a newline; `env.get(name)` gives an `Option<String>`. Each capability keeps its kind in the IR, so where the checker could not type a value and a capability of another kind would be used (a method result passed as an `&Env`), the build fails with E1805, which names both.
- `caps.fs` in M1 builds: the root of `main`'s `Fs` (and the confined path walk of §17, which rejects absolute paths, `..` and symlinks) is enforced only from M2, with the sandbox. Until then a built program would reach the whole file system through it, so every `Fs` path method (`readToString`, `writeString`, `remove`, `open`, `create`, `listDir`) fails the build with E1805 instead; `caps.fs` may still be passed around and narrowed in code that `mobius check` accepts.
- A stack overflow (for example unbounded recursion) kills the program without a message; `mobius run` reports it as exit code 101. The overflow message arrives with the M2 runtime.
- A shared borrow (`&x`, a `&T` parameter, `self: &Self`) is passed as a copy of the value; that is the same value, since nothing can change it while the borrow lives (§7.4).
- A panic prints `panic: <message>` and `  at <file>:<line>:<column>` to stderr and exits with 101 (§11). `main` returning an error prints `error: ` and the error's `Debug` form (`TooBig(n: 2000)`) and exits 1.
- Known gaps (E1805): floats, `char`, `i128`/`u128`, tuples, lists, maps, sets, slices and indexing, lambdas and function values, generic functions, structs and user-defined generic enums, traits, `&mut` borrows and `var self`/`&mut Self` receivers, `var` and destructuring parameters, `==` on structs and enums, `Display` (`${x}`) of structs and enums, raw strings, nested items, `comptime` and builtins, `for` over anything but an integer range, `errdefer` inside a loop, the `Fs` path methods (above), the other capability methods (`File`, `Reader`, `env.args`, `clock.now`, ...), and string methods other than those listed. Memory is never freed in M1 builds: values live until the program exits (drops and the per-process arena arrive with processes, M2). Debug info is not emitted yet, Windows is not supported (no linker driver or object format is set up for it), and `${s:?}` does not escape quotes inside strings.

Hot reload [M2]: `mobius run --watch` re-checks on every save and, when the check passes, compiles the changed function bodies with the Cranelift JIT and swaps them into the running debug program at the next safe point (each process's next receive or call into the changed function). The program restarts instead, from a fresh process, when any of these change: a function's signature or effects (then all its callers would need recompiling), a type's layout, a process's message type, `main`, `mobius.toml`, `mobius.lock`, the trust file or any native package; a restart re-runs every build-time check (lock hashes, trust-file approval, E1701–E1712). The reloaded code runs under the same check, OS sandbox and capabilities as the first build; a reload that fails the check is not loaded and the old code keeps running. JIT pages are W^X: written while non-executable, then flipped to execute-only; the sandbox allows that mapping only in a `--watch` debug run, never in `mobius build` output, release builds or `mobius run` without `--watch`. Production upgrades are supervisor-driven (§12.5).

Self-hosting [Later]: a Mobius compiler written in Mobius, compiled by the Rust stage-0 compiler, with its own native backend written in safe Mobius (x86-64 and ARM64), replacing Cranelift once it matches it.

Editions: from 1.0, `edition = "2027"` etc. in `mobius.toml`. Before 1.0 there are no stability promises.

Performance targets: incremental re-check after a one-function edit in milliseconds; 100k-line debug build < 10 s (checked in CI).

---

## 20. Diagnostics [M1]

### 20.1 Codes
Every diagnostic has a stable code: `E` + 4 digits (errors), `W` + 4 digits (warnings). Ranges: `E00xx` syntax, `E01xx` literals, `E03xx` bindings/functions, `E04xx` types, `E05xx` patterns, `E06xx` methods/traits, `E07xx` ownership/borrows, `E08xx` errors, `E10xx` capabilities, `E13xx` generics, `E14xx` comptime, `E15xx` modules, `E16xx` reserved, `E17xx` native code and policy, `E18xx` toolchain and testing. Codes are never reused: E0710, E1401, E1502, E1601 and E1713 are retired.

Security-relevant codes (this table lists security codes only):

| Code | Meaning |
|---|---|
| E0414 | serialiser or derive applied to a value containing a `Secret` |
| E0415 | `Secret` at comptime |
| E0418 | invalid `@json` field attribute, duplicate JSON key after renaming, unknown field attribute, or `@derive(Json)` over a capability, `Pid` or `Inbox` (§4.5) |
| E0703 | borrow in a field, payload, element, or type argument of a declared generic type (incl. owned `dyn` from a borrow-carrying source) |
| E0704 | non-sendable message (incl. `dyn` without `Sendable`) |
| E0705 | escaping capture of a borrow or non-escaping closure |
| E0711 | manual `impl Sendable` |
| E0806 | `catch` that swallows the error (§8.4) |
| E0807 | error union discarded unhandled (§8.4) |
| E0808 | `errdefer` in a function that does not return an error union (§8.5) |
| E0809 | `return`, `try`, `break` or `continue` that leaves a `defer`/`errdefer` body (§8.5), `break` or `continue` without a loop (§2.3), or `return`/`try` in a default argument (§3) |
| E0810 | `defer` or `errdefer` inside a defer body (§8.5) |
| E1001 | capability constructed by user code |
| E1002 | `main` takes something other than nothing or one `Caps` (§10) |
| E1301 | generic body uses an operation not provided by its bounds (incl. sending `T` without `T: Sendable`) |
| E1302 | borrow-carrying type argument of a generic function (except std iterator item types, §7.7) |
| E1403 | comptime code does I/O, uses a capability, calls native code or a process operation |
| E1501 | import cycle between packages (§15) |
| E1503 | dependency content hash differs from `mobius.lock` |
| E1505 | item, field or method not visible here (§15); encapsulation is a security boundary, since a module's private fields and constructors guard its invariants |
| E1508 | type in an item's signature is less visible than the item (§15) |
| E1701 | native package or Rust crate not approved by the trust file, or lock/trust mismatch |
| E1702 | build script or procedural macro in a dependency |
| E1703 | `todo()`/`unimplemented()` present in a release check or build (§21) |
| E1704 | native crate without `#![forbid(unsafe_code)]` |
| E1705 | native crate exports do not match the declared `native.mob` interface |
| E1706 | attribute or comment that tries to silence a diagnostic (§21) |
| E1707 | skipped test not allowed by the trust file |
| E1708 | `--trust` path inside the project tree |
| E1709 | sandbox disabled without trust-file approval |
| E1710 | OS sandbox unavailable and not allowed off by the trust file |
| E1711 | trust file has wrong owner or permissions, or resolves into the project |
| E1712 | forbidden construct or foreign-language source in a native crate's tree (§16); the runtime allowlist (§10) does not apply |
| E1714 | live upgrade build gains a capability, raises caps/limits/sandbox, or its lock hashes or native approvals differ (§12.5) |
| E1804 | snapshot name outside `[A-Za-z0-9_-]`, or an escaped path component over 255 bytes (§17) |

Other codes with fix-its referenced above (not security-relevant; codes are defined where they are used):

| Code | Meaning | Fix-it |
|---|---|---|
| E0005 | pipe into something that is not a call (§2.1) | add `()` |
| E0303 | positional argument after a named argument (§3) | |
| E0304 | `pure fn` takes, captures or builds a capability or process handle (§3.1) | remove `pure` |
| E0305 | `pure fn` calls a non-pure function or one with more effects (§3.1) | add the effect or remove `pure` |
| E0306 | `pure fn` may panic or diverge without declaring it (§3.1) | add `effects(panic)` / `effects(diverge)` |
| E0307 | effectful function or capturing lambda used as `pure fn(...)`, effectful impl of a `pure` trait method (§3.1, §6.2), or a capability used in a default argument (§3) | remove the effect |
| E0308 | unknown name or type name (§3), incl. another parameter in a default, or an unknown enum case in an expression | the closest name in scope |
| E0309 | wrong number of arguments or type arguments (§3, §4.6) | |
| E0310 | argument or struct field given more than once (§3, §4.5, §5.3) | |
| E0311 | generic type nests too deep, too many generic enum instances, or a tuple with more than 1,024 slots (§4.6) | |
| E0312 | type alias expands to too large a type (§4.7) | name a struct instead |
| E0313 | a struct, enum or error set contains itself by value (§4.5) | |
| E0314 | type alias refers to itself (§4.7) | |
| E0315 | a local variable in `comptime` code that is not usable as a generic argument (§14) | |
| E0316 | a standard method name declared on a standard type (§6.1) | use another name, or a struct or (except for `clone`) a distinct type |
| E0403 | operator on borrows of a non-copy type without an `impl` for `&T` (§6.3) | clone the operands |
| E0404 | struct literal missing a field without a default (§4.5) | add the field or a `...old` spread |
| E0416 | refined-type literal out of range (§4.10) | use `T.tryFrom(x)` |
| E0417 | generic refined type (§4.10) | use a concrete base type |
| E0701 | use of a moved value, incl. after a conditional or loop move or in a `defer`/`errdefer` body (§7.1) | clone at the move (`.clone()`) |
| E0702 | move out of a borrow, out of a collection by index, or out of a lambda's captures (§7.1, §7.6) | clone (`.clone()`) |
| E0706 | function returns a borrow without exactly one borrow-carrying parameter (§7.3) | |
| E0707 | borrow of a local or temporary escapes the function or outlives its owner's scope (§7.3, §7.5) | |
| E0708 | place used, borrowed or moved while a `&mut` borrow of it is live (§7.4) | |
| E0709 | place mutated, `&mut`-borrowed or moved while a `&` borrow of it is live (§7.4) | |
| E0712 | owned value passed where `&T`/`&mut T` is expected (§7.2) | insert `&` / `&mut` |
| E0713 | borrow of a temporary used after its statement (§7.2) | bind the temporary to a local |
| E0805 | `catch` on a value that is not an error union, incl. `try a catch b` (§8.4) | remove `try` (when present) |
| E1004 | `Net` or `Exec` used in a deterministic test (§17) | fake the dependency or drop `deterministic` |
| E1504 | import names no std module or module of the package (§15) | |
| E1506 | module file or directory name is not an identifier, is a keyword, or differs only in case from another module (§15) | |
| E1507 | module imported twice, or a module importing itself (§15) | |
| E1801 | `mobius publish` of a breaking API change without a major bump (§19) | bump the major version |
| E1802 | file differs from `mobius fmt` output (§19) | apply the formatted text |
| E1803 | live upgrade of a stateful process, or one whose message type changed, without `migrate` (§12.5) | add `migrate` / `migrateMsg` |
| E1805 | construct not supported by the M1 code generator yet, or a capability where another one is wanted (§19); the build stops instead of compiling it | |
| E1806 | `mobius build`/`mobius run` on a package without `main` (§19) | |
| E1807 | two `test` blocks of one package with the same name (§17) | |
| E1808 | command-line usage error, as a `--json` diagnostic (§20.3) | |
| E1809 | package or file that cannot be read, or a build that cannot create, link or move its output (§19, §20.3) | |
| E1810 | nothing matched: no typed expression at a `query type-at` position, or no test name containing the `mobius test` filter (§17, §19) | |
| E1811 | query not implemented yet (`defs`, `callers` before M2) (§19) | |
| E1812 | internal compiler error: the compiler panicked; under `--json` reported as a diagnostic with exit code 101 (§20.3) | |
| W0801 | error set listed twice in a union (§8.1) | remove the repeat |
| W1801 | deterministic replay read files that changed since the failure (§17) | |

Syntax and literal codes (§1–§2):

| Code | Meaning | Fix-it |
|---|---|---|
| E0001 | unexpected token (the message names what was expected) | |
| E0002 | chained comparison or range (§2.1, §2.2) | |
| E0003 | line starts with a binary operator, or a statement starts with prefix `-`/`&`/`&mut` (§1.3) | move the operator to the end of the previous line |
| E0004 | assignment used as an expression (§2.3) | wrap a lambda body in `{ }` |
| E0006 | semicolon (§1.3) | remove it |
| E0007 | `->` before a return type | remove it |
| E0008 | `::` path separator | replace with `.` |
| E0009 | `mut` binding | `var` (`self: &mut Self` for `mut self`) |
| E0010 | postfix `?` on an expression (§8.3) | prefix `try` |
| E0011 | unclosed delimiter | |
| E0012 | invalid character, or a file that is not valid UTF-8 | |
| E0013 | expression, type or pattern nested more than 128 levels deep | |
| E0014 | `T?`, `??` or `?.`: Mobius has no optional syntax (§9) | `Option<T>` |
| E0101 | integer literal out of range for its type (untyped literals are `int`, i64; any literal above u128's maximum) (§1.5) | |
| E0102 | unterminated string or character literal (§1.5) | |
| E0103 | invalid escape sequence (§1.5) | |
| E0104 | empty or multi-character character literal (§1.5) | |
| E0105 | malformed number literal, e.g. `0x` or a suffix (§1.5) | |

### 20.2 JSON format
`mobius check --json` writes one JSON object to stdout:
```json
{
  "version": 1,
  "diagnostics": [
    {
      "code": "E0701",
      "severity": "error",
      "message": "use of moved value `a`",
      "file": "src/main.mob",
      "span": { "start": { "line": 3, "col": 7, "offset": 41 }, "end": { "line": 3, "col": 8, "offset": 42 } },
      "labels": [
        { "span": { "start": { "line": 2, "col": 9, "offset": 27 }, "end": { "line": 2, "col": 10, "offset": 28 } },
          "message": "value moved here" }
      ],
      "notes": ["`User` does not implement copy semantics"],
      "fixes": [
        { "message": "clone the value instead of moving it",
          "applicability": "maybe-incorrect",
          "edits": [ { "file": "src/main.mob",
                       "span": { "start": { "line": 2, "col": 9, "offset": 27 }, "end": { "line": 2, "col": 10, "offset": 28 } },
                       "replacement": "a.clone()" } ] }
      ],
      "explain": "mobius check --explain E0701"
    }
  ],
  "truncated": 0,
  "summary": { "errors": 1, "warnings": 0 },
  "counts": { "panicSites": 3, "catchSites": 5, "nativeCalls": 0 }
}
```
- Lines and columns are 1-based; `col` counts Unicode scalar values; `offset` is a 0-based byte offset. `end` is exclusive.
- `severity`: `error | warning | note`.
- `applicability`: `machine-applicable` (safe to apply automatically), `maybe-incorrect`, `has-placeholders`.
- Edits within one fix never overlap and are applied together.
- At most 100 diagnostics are listed per file; `truncated` counts the rest, which `summary` still includes.
- Text is JSON-escaped, and so are control, bidirectional and zero-width characters (`\u` escapes).
- `counts` reports panic sites (`panic`, `!` unwraps, `todo`/`unimplemented`), `catch` sites and native-package calls in the checked package, so a harness can block changes that increase them.
- Name resolution and type checking run only on a file that parses without errors, so a syntax error hides type errors until it is fixed.
- Without `--json`, the same diagnostics are rendered for humans (ariadne/codespan style).

### 20.3 JSON output of build, run, test and query
`mobius build`, `run`, `test` and `query` take `--json` (before any `--` of `run`). Every run then writes exactly one JSON object and a newline to stdout, and nothing to stderr, whether it succeeds or fails, including usage errors; exit codes are as without `--json` (§19). The object starts with the fields every command shares:
```json
{
  "version": 1,
  "command": "build",
  "ok": true,
  "diagnostics": [],
  "truncated": 0,
  "summary": { "errors": 0, "warnings": 0 }
}
```
- `version` is 1 and changes only when a field is removed or changes meaning; new fields may be added.
- `command` is `build`, `run`, `test` or `query`; `ok` is true exactly when the command exits 0. So `run` of a program that exits non-zero has `ok` false with no diagnostics; its `exitCode` says why.
- An internal compiler panic still writes one document: the common fields only, with an E1812 diagnostic, `ok` false and exit code 101.
- `diagnostics`, `truncated` and `summary` are as in §20.2: check and code generator diagnostics (E1805, E1806) carry `file` and `span`. An error that belongs to no source position has `file` and `span` set to `null`: a usage error (E1808), a package that cannot be read or a build that cannot write or link (E1809), nothing matched (E1810), or a query that is not implemented (E1811).
- Text is escaped as in §20.2, program output included.
- Under `--json` the output of a program (`run`) or test is captured and written into the document when it ends, never streamed.

Then per command:
- `build`: `"executable"`: the path of the built executable, or `null` when the build failed.
- `run`: `"executable"` as for `build`; `"exitCode"`: the program's exit code (101 when it was killed by a signal, §19), or `null` when it did not run; `"stdout"` and `"stderr"`: what the program wrote, each kept up to 1 MiB as for tests (§17), empty when it did not run; `"stdoutTruncated"` and `"stderrTruncated"`: whether that stream went over 1 MiB and was cut (false when it did not run). The program's stdin is the command's own.
- `test`: `"tests"`: one object per selected test, in source order, with `name`, `file`, `line` and `col` of the `test` keyword, `outcome` (`passed | failed | skipped`), `reason` (empty on a pass; `panicked`, `returned an error`, `timed out after N s`, `skipped`, ...) `output` (the test's stdout, then its stderr, capped as in §17), and `stdoutTruncated` and `stderrTruncated` as for `run`; `"totals"`: `{ "passed", "failed", "skipped", "filteredOut" }`. A run that stops before any test runs (a check or build error) has an empty `tests` and zero totals.
- `query`: `"query"`: the query asked for (`type-at`, or `null` when none was understood); `"result"`: for `type-at`, `{ "file": "src/main.mob", "span": { ... }, "type": "i32" }` with `file` as given on the command line and `span` as in §20.2, or `null` when the query failed. `type` is the type as written in source (`i32`, `List<String>`, `fn(i32, i32) i32`), or `integer` for an unsuffixed integer literal whose type is not fixed (§19).

---

## 21. No-loophole rules

Nothing in Mobius lets code opt out of a check. This matters most for agent-written code, where a silenced check is the easiest way to make an error disappear.
- No way to silence a compiler error, warning or lint: there is no `@allow`, ignore comment, or `nolint` equivalent (E1706 for an attribute or `// mobius:` comment that attempts it). Fix the code instead.
- No `any` type, no type-erasing casts and no unchecked casts: `as` converts numbers only, with traps (§4.2); `dyn Trait` is checked (§6.4).
- `todo()` and `unimplemented()` type-check as `never` and panic when reached; `mobius check --release` and `mobius build --release` fail with E1703 if any call to them is present in the package.
- Errors cannot be swallowed: a `catch` must handle, return, log or rethrow (E0806), and an error union cannot be dropped (E0807).
- Tests cannot be skipped silently (§17, E1707).
- `mobius check --json` reports counts of panic sites, catch sites and native calls (§20.2) so a harness can block increases.
- No `unsafe`, raw pointers, pointer casts or unchecked send; native code only through approved Rust crates (§16). Bounds and overflow checks are always on (§4.2, §19).

---

## 22. Threat model

Mobius aims to make untrusted dependencies and agent-written code safe to run with only the capabilities they are given.

**Protects against:** memory-unsafety in Mobius code (none is expressible); a pure-Mobius dependency or generated code reaching files, env, network, clock or processes it was not passed (capabilities including `Exec`, narrowing); the whole program, including native crates and `./target/app` run directly, exceeding its grant (the self-applied OS sandbox, failing closed); unapproved or tampered native code (out-of-project trust file keyed by the resolved project path, so a clone elsewhere gets no trust; content hashes; fail-closed checks); code running at install or build time (no build scripts; the one exception is the runtime's own build, where `aws-lc-sys` runs a build script to compile AWS-LC); accidental formatting or logging of secrets (`Secret<T>`); code reaching OS entropy without a `Random` capability, or crypto APIs fed a seeded RNG (key generation and nonce helpers accept only `Random`; importing a key from bytes takes `Secret` input); bugs and timing side channels in the runtime's own TLS, crypto and randomness code and in its use of the `aws-lc-rs` provider (in scope for reports; they aim to be constant-time where secrets are involved); shell injection through std APIs, and [Later] SQL and HTML injection through the std `sql`/`html` APIs; one process exhausting memory or CPU, when limits are set (the root's CPU default is unlimited), and a flood of messages or spawns (mailbox budgets, root-wide caps); silently weakened checks (§21).

**Does not protect against:** anyone who can write the approved project path (it is the only trust key); an approved native crate acting outside the capabilities passed to it but within the whole program's grant (it is trusted code; capability confinement is a guarantee only for pure-Mobius code; the sandbox and native packages both land in M2, so no unsandboxed native code runs in M1); host-level network filtering at the OS layer (when `Net` is granted, hosts are enforced only by the runtime's `Net` checks); bugs in approved native Rust crates and their dependencies (including `unsafe`), the Rust standard library, the Mobius runtime and std (other than their TLS, crypto and randomness code, above), the code generator, or the operating system; logic errors in code that holds a capability; side channels in user code, native crates or anything outside the runtime's TLS, crypto and randomness (those are in scope above); denial of service within granted limits, including a process starving a single receiver by keeping its mailbox full (accepted: the receiver sees `MailboxFull` at senders, not a crash); flaws inside `aws-lc-rs`/`aws-lc-sys` themselves, the runtime's one C-backed crate (accepted risk: its C core has FIPS 140-3 validation; it is pinned by version and checksum, and changes need owner approval; a memory-safety bug in it is outside what Mobius's own checks can rule out, and is reported upstream as well as to Mobius).

Vulnerabilities are reported as described in `SECURITY.md`.

---

## 23. Design questions

Open questions:

| # | Topic | Status |
|---|---|---|
| Q16 | TLS trust roots, custom CA and client certificates | **Open:** provider decided (`aws-lc-rs`, pinned; §10); bundled `webpki-roots` (no extra grant) vs the OS store (needs `Fs`/Keychain access in the sandbox); API for custom CAs and client certs undecided |
