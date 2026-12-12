# The Mobius Programming Language — Specification

Version 0.1 (draft). Status: experimental, no stability promise before 1.0.

Mobius is a statically typed, compiled language designed primarily for AI agents. Goals: one way to write each thing, ownership without lifetime syntax, explicit errors and effects, Erlang-style processes, and machine-readable diagnostics. The compiler is written in Rust and emits C.

This document is normative. Semantics are defined here, not by the generated C. Each section is tagged with the milestone that implements it: **[M1]**, **[M2]**, **[M3]**, or **[Later]**. Items marked **Open question** are provisional resolutions awaiting owner approval; they are collected in §21.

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
- a binary operator (`+ - * / % +% -% *% == != < <= > >= && || ?? catch = += -= *= /= %= & | ^ << >> ..  ..=`),
- `,` `(` `[` `{` `.` `?.` `=>` `:`,

or the next line's first non-blank token is `.` or `?.` (method-chain continuation; **Q1**, accepted). Newlines inside `( )` and `[ ]` are ignored. Inside `{ }` newlines separate statements/fields/arms; `,` may also separate.

```
let total = price +
    tax                          // ✓ continues: line ends with `+`
let names = users
    .filter(u => u.active)       // ✓ continues: next line starts with `.`
    .map(u => u.name)
let x = a
    + b                          // ✗ E0001: `+ b` parsed as a new statement; unary `+` does not exist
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
as break catch comptime const continue data defer dyn else ensures enum errdefer error
escaping false fn for if impl import in let loop match null ok pub requires return
self Self struct test trait true try type unsafe var while
```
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

String templates: a string literal containing `${` is a **template** and has type `String` (owned); a literal without templates has type `&str` (static). Grammar: `template_part = "${" expr [ ":?" ] "}"`. The lexer tracks brace depth inside `${ }`, so nested string literals are allowed: `"${email ?? "none"}"`. `${x}` formats with `Display`, `${x:?}` with `Debug` (§6.6). `${` must be escaped as `\${` to appear literally.

### 1.6 Operators and punctuation
```
+ - * / %   +% -% *%   == != < <= > >=   && || !   & | ^ ~ << >>
= += -= *= /= %=   . ?. ?? ! ? & &mut => .. ..= ... : , ( ) [ ] { } @
```

---

## 2. Syntax grammar [M1 unless noted]

```
file        = { import } { item }
import      = "import" path [ "as" ident ]                       // §15
path        = ident { "." ident }

item        = { attribute } [ visibility ] ( fn_decl | struct_decl | enum_decl
            | trait_decl | impl_decl | const_decl | type_alias | error_decl )
            | test_decl
attribute   = "@" ident [ "(" args ")" ]                          // e.g. @extern("C"), @derive(...)
                 // an `@ident(...)` is an attribute only when the next token is an item keyword,
                 // `pub`, `test`, or another attribute; otherwise it is a builtin call expression
visibility  = "pub" [ "(" "pkg" ")" ]

fn_decl     = "fn" ident [ generics ] "(" [ params ] ")" [ ret_type ] [ contracts ] fn_body
params      = param { "," param } [ "," ]
param       = [ "comptime" ] pattern ":" type [ "=" expr ]       // default value
            | [ "var" ] "self" [ ":" type ]                      // receiver, first only (§6.1)
ret_type    = [ err_set ] "!" type | type                        // `E!T`, `!T`, or `T`
err_set     = path { "|" path }                                  // `E1 | E2` (§8.1)
fn_body     = block | "=" expr
contracts   = { ( "requires" | "ensures" ) expr }                // [M3]

struct_decl = [ "data" ] "struct" ident [ generics ] "{" [ field { [","] field } [","] ] "}"
field       = [ visibility ] ident ":" type [ "=" expr ]            // separate with newline or `,`
enum_decl   = "enum" ident [ generics ] "{" case { "," case } [","] "}"
case        = ident [ "(" field_list ")" ]                       // payload fields are named
field_list  = ident ":" type { "," ident ":" type }
error_decl  = "error" ident "{" case { "," case } [","] "}"      // an enum usable as an error set (§8)
trait_decl  = "trait" ident [ generics ] "{" { fn_sig | fn_decl } "}"
fn_sig      = "fn" ident [ generics ] "(" [ params ] ")" [ ret_type ]
impl_decl   = "impl" [ generics ] [ path [ generic_args ] "for" ] type "{" { [visibility] fn_decl } "}"
const_decl  = "const" ident [ ":" type ] "=" expr                // evaluated at comptime
type_alias  = "type" ident [ generics ] "=" type
test_decl   = "test" string_lit block

generics    = "<" gparam { "," gparam } ">"                     // [M2]
gparam      = ident [ ":" bound ] | "comptime" ident ":" type
bound       = path [ generic_args ] { "+" path [ generic_args ] }

type        = path [ generic_args ]                              // i32, User, List<User>
            | "&" type | "&mut" type                             // borrow (params/locals only, §7)
            | type "?"                                           // optional; `&T?` is `&(T?)`, `(&T)?` an optional borrow
            | "[" "]" type                                       // slice
            | "[" expr "]" type                                  // fixed array, size is comptime
            | "(" type { "," type } ")"                          // tuple; "()" = void
            | [ "escaping" ] "fn" "(" [ type { "," type } ] ")" [ ret_type ]  // function type (§7.6)
            | "dyn" path [ generic_args ]                        // [M2]
            | "*" type | "*mut" type                             // raw pointer, unsafe only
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
binop_expr  = unary { binop unary }                              // no `catch`
catch_tail  = "catch" ( ident "=>" ( binop_expr | block ) | binop_expr )   // §8.4; left-assoc, looser than `??`
unary       = { "!" | "-" | "~" | "&" | "&mut" | "try" } cast
cast        = postfix { "as" type }
postfix     = primary { "." ( ident | int_lit ) | "?." ident | call | index | "!" }
call        = [ generic_args ] "(" [ arg { "," arg } [","] ] ")"
arg         = [ ident ":" ] expr | "..." expr                    // named arg, spread
index       = "[" expr "]" | "[" [expr] ".." ["="] [expr] "]"    // slicing (no char indexing on strings)
primary     = literal | "null" | ident | "self" | "(" expr ")" | tuple | list_lit | struct_lit
            | block | if_expr | match_expr | for_expr | while_expr | loop_expr
            | "return" [ expr ] | "break" [ expr ] | "continue"
            | "comptime" ( block | expr ) | "unsafe" block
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
            | "(" pattern { "," pattern } ")"                    // tuple
            | "[" [ pattern { "," pattern } ] [ "," "..." ident ] "]" // slice
            | pattern "|" pattern
            | "null"
fpat        = ident [ ":" pattern ]
range_pat   = [ "-" ] literal ( ".." | "..=" ) [ "-" ] literal   // e.g. -10..=-1
```
A struct destructuring pattern must name every field or end with `..` to ignore the rest (E0503 otherwise). In `let`, a field ignored by `..` stays in the source.

**Struct literals in conditions.** In the head of `if`, `while`, `for ... in`, and `match`, a `path {` is never a struct literal; the `{` opens the body. Wrap a literal in parentheses there: `if p == (Point { x: 0, y: 0 }) { }`.

### 2.1 Operator precedence (highest first)
| Level | Operators | Assoc |
|---|---|---|
| 1 | postfix `.` `?.` call index `!` (unwrap-or-panic) | left |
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
| 14 | `??` | right |
| 15 | `catch` | left |
| 16 | `=>` (lambda) | right |

`try` operand: see §8.3. `as` binds tighter than binary operators: `a + b as i64` is `a + (b as i64)`.

### 2.2 Generic-argument disambiguation
There is no turbofish. On `ident <`, the parser speculatively parses `generic_args`; it commits if the closing `>` is immediately followed by `(`, `.`, `{` (struct literal), `)`, `,`, `]`, `}`, `=`, or end of line; otherwise `<` is less-than. `f<T>(x)` is a generic call. Consequently `(a < b, c > (d))` parses as a one-element tuple holding the generic call `a<b, c>(d)`; write `(a < b, (c > d))` for two comparisons. `a < b > (c)` alone is rejected as chained comparison (E0002).

### 2.3 Expression orientation
Blocks, `if`, `match`, and `loop` (via `break value`) are expressions. `if` without `else` has type `void`. `fn f() T = expr` is shorthand for `fn f() T { expr }`. `return`, `break`, `continue`, and `panic(...)` have type `never`, which coerces to any type. Assignment is a statement, not an expression: `x = y` has no value and cannot appear where an expression is required (E0004); use a block, as in `=> { n += by }`.

### 2.4 Evaluation order
Left to right, always: the callee, then arguments in **source order** (named arguments included), then omitted defaults in parameter order; binary operands left then right (`&&`, `||`, `??`, `catch` short-circuit); struct literal fields in source order (the `...old` spread last); `list[i()] += f()` evaluates the place (`list`, `i()`) once, then `f()`. At scope exit, `defer`s and drops interleave in reverse order of registration/declaration (§7.5).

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
- Named and default arguments: any parameter may be passed by name; positional arguments must precede named ones; parameters with defaults may be omitted. Defaults are evaluated at each call.
- No function overloading: one name per scope (E0302).
- Lambdas: `x => expr`, `(a, b) => expr`, `(x: i32) => { ... }`. There is no implicit `it` parameter and no trailing-lambda call syntax.
- Function values: named functions and non-capturing lambdas have type `fn(A) R`. Capturing lambdas are described in §7.6.
- A block-bodied function without a return type returns `void` (`fn log(s: &str) { ... }`).

```
fn greet(name: &str, greeting: &str = "Hello") String = "${greeting}, ${name}"
greet("Ada")                       // ✓ "Hello, Ada"
greet("Ada", greeting: "Hi")       // ✓
greet(greeting: "Hi", "Ada")       // ✗ E0303 positional after named
```

---

## 4. Types [M1 unless noted]

### 4.1 Primitive types
| Type | Notes |
|---|---|
| `i8 i16 i32 i64 i128` `u8 u16 u32 u64 u128` | fixed-width integers |
| `int` | alias for `i64` |
| `isize usize` | pointer-sized; used for lengths/indices |
| `f32 f64` | IEEE-754 |
| `bool` | `true`/`false` |
| `char` | Unicode scalar value (4 bytes) |
| `void` | unit type `()`, one value |
| `never` | no values; type of diverging expressions |

### 4.2 Numeric rules
- No implicit conversions, including widening. Convert with `x as T` (numeric only): int→int traps if the value does not fit; float→int traps on NaN/out of range; int→float rounds to nearest. Lossless checked helpers: `T.from(x)` (compile-time-proven lossless) and `T.tryFrom(x) T?`.
- `+ - * /` and unary `-` trap on overflow **in all build modes** (debug and release); this includes `MIN / -1`, `MIN % -1`, and `MIN.abs()`. Integer division or `%` by zero traps. A trap is a panic (§11).
- Integer `/` truncates toward zero; `a % b` has the sign of `a` (`-7 / 2 == -3`, `-7 % 2 == -1`).
- Floats follow IEEE-754: `1.0 / 0.0` is `inf`, `0.0 / 0.0` is NaN; float ops never trap.
- Wrapping operators: `+% -% *%`. Saturating and checked variants are std functions: `a.saturatingAdd(b)`, `a.checkedAdd(b) T?`.
- Shifts: the shift amount has the left operand's type; an amount that is negative or ≥ bit width traps. `>>` on signed integers is arithmetic (sign-extending), on unsigned it is logical.
- Comparisons require identical types.

```
let a: i32 = 5
let b: i64 = a           // ✗ E0401 mismatched types: expected i64, found i32 (fix: `a as i64`)
let c: i64 = a as i64    // ✓
let d: u8 = 255 +% 1     // ✓ 0
```

### 4.3 Strings [M1]
- `String`: owned, growable, UTF-8. `&str`: borrowed UTF-8 slice. String literals without templates have type `&str` (static); template literals have type `String` (§1.5).
- Borrow conversion: `&String` coerces to `&str` wherever `&str` is expected. At call sites the `&` is explicit (Q8): `greet(&name)` with `name: String`; passing `name` is E0712. A returned place is borrowed by the result type (`fn name(self: &User) &str = self.name`, §7.3).
- Byte-range slicing: `s[a..b]` yields `&str`; traps if `a`/`b` are not on char boundaries. `s.len()` is the byte length.
- Iteration: `for c in s.chars()` (chars), `s.bytes()` (u8). `s[i]` is E0402 (no char indexing; fix suggests `s.chars().nth(i)` or `s.bytes()[i]`).
- `str` in a type position is an alias for `&str`, so a struct field typed `str` is a borrow field (E0703); use `String` for owned fields (**Q2**, accepted: `&str` is canonical; `str` is only an alias).
- Concatenation uses templates or `String.push(&str)`; `+` is not defined on strings.

### 4.4 Composite types
- Tuples `(A, B)`; access `t.0`, `t.1`.
- Fixed arrays `[N]T`, `N` comptime-known. Value type; copies if `T` copies.
- Slices `[]T`: a borrowed view (pointer + length) into an array, list, or string bytes. `[]T` is a borrow type and follows §7 rules; `[]mut T` does not exist—use `&mut List<T>` or `&mut [N]T` (**Q3**, accepted).
- `List<T>`, `Map<K, V>`, `Set<T>`: owned std collections. Literal `[1, 2, 3]` has type `List<T>` unless the expected type is `[N]T`.
- Indexing `xs[i]` traps when out of bounds; `xs.get(i)` returns `(&T)?`, an optional borrow (§7.8, Q10).

In M1 the std collection types and `T?`/error unions are compiler-provided generics; user-defined generics arrive in M2.

### 4.5 Structs
```
struct User {
    name: String
    email: String?
    age: i32 = 0          // default used when omitted in a literal
}
let u = User { name: "Ada".toString(), email: null }
let older = User { age: 40, ...u }        // spread: remaining fields moved from u; u is consumed
let { name, .. } = older                  // moves `name` out; `older` is partially moved
let { name: n2, email, age } = User.new("Bo".toString())   // all fields named: no `..`
```
A value literal of type `T` coerces to `T?` wherever `T?` is expected (`email: null` above, `next: a` in §7.8); this is the only implicit coercion besides `never`.
- Fields are private to the module unless `pub`.
- `data struct` is sugar: it auto-derives `Debug, Eq, Hash, Clone` (**[M3]** with derive; in M1 `data` is accepted and derives `Eq` and `Debug` built in; **Q4**, accepted).

### 4.6 Enums
```
enum Shape { Circle(r: f64), Rect(w: f64, h: f64), Empty }
let s = Shape.Circle(r: 1.0)     // or Circle(1.0) when the expected type is Shape
```
Cases are referenced as `Shape.Circle` or, when the expected type is known (patterns, arguments, `let s: Shape = ...`), unqualified `Circle`. Enums are tagged unions; payload fields are named and may be passed positionally.

### 4.7 Type aliases
`type UserId = u64` is a transparent alias. For a distinct type use a one-field struct.

### 4.8 Type inference
Local, bidirectional, within a function body (unification; no inference across function signatures). Function parameter and `pub` return types must be written. Private functions may omit the error set (§8) but not the success type, except with `= expr` bodies where the return type may be omitted for private functions (**Q5**, accepted).

### 4.9 Copy vs move
Copy types: all primitives, `&T` (shared borrows), capabilities (§10), the std handle types `Id<T>`, `Pid<M>`, `Duration`, and `Instant`, fixed arrays and tuples of copy types. Every other type—including all user structs and enums—moves. Duplicate explicitly with `x.clone()` (trait `Clone`). (**Q6**, accepted: no user type is copy; there is no opt-in.)

---

## 5. Control flow and patterns [M1]

### 5.1 if / while / loop / for
```
if x > 0 { a() } else if x < 0 { b() } else { c() }
if let Circle(r) = shape { print("${r}") }
while let line = reader.next() { ... }   // binds while the optional is present (Q7)
for i in 0..10 { }            // range, exclusive
for (i, x) in xs.enumerate() { }
for { name, .. } in users { }      // destructuring pattern
```
`for` consumes the iterable (`for x in list` moves each element out and consumes `list`); iterate by borrow with `for x in list.iter()` (yields `&T`) or `list.iterMut()` (yields `&mut T`).

### 5.2 match
- Exhaustive (E0501 lists missing patterns and offers a fix inserting arms).
- Arms are tried top to bottom; guards `if cond`. Unreachable arm is warning W0502.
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
Irrefutable patterns are allowed in `let`, `var`, parameters, lambda params, and `for`. Refutable patterns need `if let`, `while let`, `match`, or the `let ... else`-style forms in §9 (`let x = opt ?? return`).

### 5.4 Optional patterns
In patterns, `null` matches the absent case and a plain binding against `T?` in `if let` binds the present value: `if let v = opt { ... }`. (**Q7**, accepted: there is no `Some`; this is the minimal form.)

---

## 6. Traits and methods [M1 for methods; traits M2 except built-ins]

### 6.1 Methods
Methods live in `impl Type { ... }` blocks in the **same module** as the type. The receiver is the first parameter named `self` with type `Self`, `&Self`, or `&mut Self`; the type may be omitted (`self` = `&Self`, `var self`/`mut self` not allowed—write `self: &mut Self`).
```
impl User {
    pub fn new(name: String) User = User { name, email: null }
    pub fn greet(self) String = "Hi ${self.name}"        // template: String
    pub fn rename(self: &mut Self, n: String) { self.name = n }   // no return type: void
    pub fn intoName(self: Self) String = self.name      // consumes
}
u.greet()
u.rename("Bo".toString())
```
Method calls auto-borrow the receiver (`u.greet()` borrows `u`). No extension functions: you cannot add methods to a type outside its module (E0601).

### 6.2 Traits
```
trait Display { fn fmt(self, out: &mut Formatter) void }
impl Display for User { fn fmt(self, out: &mut Formatter) { out.write(self.name) } }
```
An `impl Trait for Type` must appear in the module of `Trait` or of `Type` (orphan rule, E0602). Traits may give default method bodies. No trait inheritance; a bound may require several traits (`T: Eq + Hash`).

### 6.3 Operator overloading
Only via std traits: `Add Sub Mul Div Rem Neg` (`+ - * / % -x`), `Eq` (`== !=`), `Ord` (`< <= > >=`), `Index` (`[]`). No other operators are overloadable. Operator traits take `self` (and the right operand) by value, so `a + b` moves non-copy operands. For a non-copy `T`, `&a + &b` uses `impl Add for &T` if one is defined; otherwise it is E0403 with a fix-it suggesting `a.clone() + b.clone()`.

### 6.4 Structural `dyn` [M2]
`dyn Trait` is a fat pointer (data + vtable). Any type whose methods structurally match the trait's signatures (name, parameter and return types) coerces to `dyn Trait`, Go-style, without an `impl`. `dyn Trait` values are owned (boxed in the current allocator) unless written `&dyn Trait`. Generic bounds (`T: Trait`) are nominal: they require an `impl`.
- Coercing to an owned `dyn Trait` requires a source type that is not borrow-carrying (§7.2): a `filter(p)` iterator over a borrow, or a non-escaping closure, cannot become `dyn Iterator` (E0703 when stored, E0705 when returned). `&dyn Trait` is itself a borrow.
- A `dyn Trait` value is **not sendable** (E0704) unless written `dyn Trait + Sendable`. `Sendable` is a built-in marker bound satisfied by types that own no borrows and no raw pointers; a pointer-carrying type is never `Sendable`, and coercing one to `dyn T + Sendable` is E0710. A type-erased value (a `dyn T` without `Sendable`, or any other erased value) never satisfies `Sendable` and cannot be coerced to `dyn T + Sendable` (E0704):
```
let a: dyn Reader = PtrReader { p }
let b: dyn Reader + Sendable = a          // ✗ E0704 `dyn Reader` is not Sendable
```
- `Sendable` is auto-derived only, from a type's structure; writing `impl Sendable for T` is E0711. Generic code that sends a value of type parameter `T` (via `send`, `spawn.start`, or a `dyn ... + Sendable` coercion) must declare `T: Sendable`, checked at the definition (E1301). Since no pointer-carrying type satisfies `Sendable`, a generic `T: Sendable` path can never carry a raw pointer; the only way to send one is `unsafe { pid.sendUnchecked(v) }` (§12.1).

### 6.5 Built-in traits
`Clone, Eq, Ord, Hash, Debug, Display, Drop, Iterator, Add…Index`. `Drop` has `fn drop(self: &mut Self)` and runs when the owner ends (§7.5).

### 6.6 Display/Debug in templates
`"${x}"` requires `x: Display`; `"${x:?}"` uses `Debug`. Primitives, strings, and `Duration` implement both. Templates always produce `String` (§1.5).

---

## 7. Ownership and borrowing [M1]

### 7.1 Ownership
Every value has exactly one owner (a binding, field, element, or temporary). Assignment, argument passing, returning, and capturing **move** non-copy values. Using a moved-from binding is E0701. Moving out of a field is allowed only from an owned local that is then not used as a whole (partial move); moving out of a borrow is E0702.

```
let a = User.new(n)
let b = a
print(&a.name)       // ✗ E0701 use of moved value `a` (moved on line 2); fix: `let b = a.clone()`
```
Conditional moves: a value moved on any path is treated as moved after the join (E0701).

### 7.2 Borrows
`&T` is a shared (read-only) borrow; `&mut T` is an exclusive borrow. Borrows are created explicitly with `&x` / `&mut x`. A borrow parameter must be passed an explicit borrow at the call site: `total(&prices)`, `addTax(&mut prices)` (**Q8**, decided). Passing an owned value where `&T`/`&mut T` is expected is E0712, with a fix-it inserting `&` (or `&mut`). Method receivers stay implicit, as in Rust: `list.push(x)` borrows `list` mutably without `&mut`, and `u.greet()` borrows `u`. `&` or `&mut` applied to a temporary (`area(&Circle(1.0))`, `fill(&mut List<u8>.new())`) borrows it until the end of the enclosing statement; there is no lifetime extension. Using such a borrow after its statement is E0713 (`let r = &make()` then `use(r)`; `let it = makeList().iter()` then iterating `it`); fix: bind the temporary to a local first. A value already of type `&T` is passed as is (`f(s)` where `s: &T`). `&mut x` requires `x` declared `var` (or itself `&mut`).

**Where borrows may live.** A borrow type (`&T`, `&mut T`, `[]T`, `&str`, `dyn` borrows, or any type containing one—"borrow-carrying" types such as iterators) may appear only as:
1. a function parameter type;
2. the type of a local binding (inferred or written) inside a block;
3. a function return type, under rule 7.3.

Non-escaping function values (a `fn` parameter not typed `escaping`, and any lambda that captures locals by reference) are also borrow-carrying. Generic type arguments may not be borrow-carrying (§13, E1302).

It may **not** appear in struct/enum fields (E0703), list/map element types (E0703), process messages (E0704), captures of escaping closures (E0705), or `const`s (except `&str` literals, which are static).

### 7.3 Returning borrows (the only elision rule)
A function may return a borrow-carrying type only if it has **exactly one** borrow-carrying parameter (counting `self`); the result is tied to that parameter. Otherwise E0706. Exception: a function with **zero** borrow-carrying parameters may return `&str` only if every returned value is a string literal (static).
```
fn first(xs: []i64) &i64 = &xs[0]                 // ✓ tied to xs
fn longer(a: &str, b: &str) &str = a              // ✗ E0706 two borrowed params; return String instead
fn name(self: &User) &str = self.name             // ✓ via self (&String → &str, §4.3)
fn make() &str = "lit"                            // ✓ zero borrow params, static literal
fn bad() &User { let u = User.new(n); &u }        // ✗ E0707 borrow of local `u` escapes
```

### 7.4 Aliasing rules (checked per function, flow-sensitive)
- While a `&mut` borrow of a place is live, no other borrow of that place (or overlapping place) may be used, and the owner may not be read, written, or moved (E0708).
- While any `&` borrow is live, the place may not be mutated or moved (E0709).
- A borrow is live from creation to its last use (non-lexical). A returned borrow (7.3) keeps its source parameter's argument borrowed for as long as the result is live.
- Disjoint fields of the same struct may be borrowed independently (`&mut a.x` and `&a.y`). Index projections never count as disjoint: `&mut v[i]` conflicts with `&v[j]` for any `i`, `j`.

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

### 7.5 Drop and scope
A value is dropped when its owner goes out of scope (reverse declaration order), after `defer`s registered later in that scope (§8.5). Moved-from bindings are not dropped. Values overwritten by assignment are dropped first. There is no unwinding (§11): on panic, destructors of the panicking process do not run; its arena is freed wholesale.

### 7.6 Closures
A lambda may capture locals. Captures are by **move** for non-copy types unless the lambda is non-escaping.
- **Non-escaping** lambda: passed directly as an argument to a parameter of function type and not stored (every function-typed parameter is non-escaping unless its type is `escaping fn(...)`; **Q9**, accepted). Non-escaping lambdas may capture borrows and refer to locals by reference.
- **Escaping** lambda: stored in a field, returned, sent, or passed to an `escaping fn` parameter. It must not capture borrows (E0705); non-copy captures are moved in.
- A non-escaping function value is borrow-carrying (§7.2): it may not be stored inside a value that is returned or stored in a field. Only `escaping fn` values (owning their captures) may be.
```
fn f(xs: &List<i64>, p: fn(&i64) bool) Iter<&i64> = xs.iter().filter(p)                // ✗ E0706 two borrow-carrying params (`xs`, non-escaping `p`)
fn evens(xs: &List<i64>) Iter<&i64> = xs.iter().filter(x => x % 2 == 0)                   // ✓ §7.3: one borrow-carrying param
fn g(xs: &List<i64>, p: fn(&i64) bool) List<i64> = xs.iter().filter(p).copied().collect()   // ✓ iterator stays local; result owned
```
- Type: a capturing lambda has an anonymous closure type that coerces to `fn(A) R` when passed to a non-escaping parameter and to `escaping fn(A) R` when it captures no borrows.
- A lambda stored inside a lazy iterator adapter (`.filter`, `.map`, ...) is part of that iterator value. While the iterator stays in a local, the lambda is non-escaping and may borrow locals. If the adapter is **returned or stored**, the lambda counts as escaping: its captures are copied or moved in (owned), it may not borrow any local (E0705), and the only borrow it may carry is the parameter the result is tied to under §7.3. Items produced by `map` and similar adapters must likewise be owned or come from the tied parameter (E0705).

```
let limit = 18
let adults = users.iter().filter(u => u.age >= limit)     // ✓ iterator in a local; lambda borrows `limit`
fn makeAdder(n: i64) escaping fn(i64) i64 = x => x + n    // ✓ copies n
fn multiples(xs: &List<i64>) Iter<&i64> {
    let k = 2
    xs.iter().filter(x => x % k == 0)                      // ✓ returned adapter; `k: i64` is copied in
}
fn bad(xs: &List<i64>, names: List<String>) Iter<&i64> {
    let banned = names.first()!                            // banned: &String, borrows a local
    xs.iter().filter(x => x.toString() != banned)          // ✗ E0705 returned lambda borrows local `names`
}
fn bad2(xs: &List<i64>) Iter<&i64> {
    let y = 5
    xs.iter().map(_ => &y)                                 // ✗ E0705 item borrows local `y`, not `xs`
}
```

### 7.7 Non-escapable values
Values of borrow-carrying types follow the same placement rules: they live in locals and parameters only.
- The std iterator and adapter types (`Iter<I>`, and the values returned by `.iter()`, `.iterMut()`, `.filter`, `.map`, `.enumerate`, ...) are built-in **non-escapable** types whose item type `I` may be a borrow. Mobius has no lifetime syntax; such a type is written with its item type only: `list.iter()` on a `List<T>` has type `Iter<&T>`, `list.iterMut()` has type `Iter<&mut T>`, and adapters keep the `Iter<...>` form with their new item type.
- A borrow or borrow-carrying item type (`Iter<&T>`, `Iter<(usize, &T)>`, `Iter<Iter<&T>>`) is permitted only for these std iterator types; it is the one exception to the no-borrow generic bound (§13, E1302). Any `Iter<&T>` value is itself borrow-carrying (§7.2): it may not be stored in a field (E0703), sent (E0704), or coerced to an owned `dyn` (§6.4), and it may be returned only under §7.3 (exactly one borrow-carrying parameter).
- The exception covers only the std iterator types themselves: a user type parameter can never be bound to a borrow item type. `fn total<T: Add>(it: Iter<T>) T` called with `xs.iter()` binds `T = &i64`, which is E1302. Use `total(xs.iter().copied())` (owned items) or a non-generic function such as `fn total(it: Iter<&i64>) i64`.

### 7.8 Arenas and handles
For graphs, caches, and cyclic structures use `std.arena.Arena<T>`, which owns its elements and hands out generational handles `Id<T>` (copy type: index + generation). `arena.get(id) (&T)?` returns an optional borrow (absent if the slot was freed and reused). There are no `Rc`, `RefCell`, `Arc`, `Send`, or `Sync`.
```
struct Node { value: i64, next: Id<Node>? }
var nodes = Arena<Node>.new()
let a = nodes.insert(Node { value: 1, next: null })
let b = nodes.insert(Node { value: 2, next: a })
if let n = nodes.getMut(a) {       // n: &mut Node
    n.next = b                     // cycle via handles ✓ (b: Id<Node> coerces to Id<Node>?)
}
```
(**Q10**, accepted: optional-borrow spelling `(&T)?`.)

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
Error sets compose with `|`: `LoadError | FsError` is the union of their cases (case names must not collide, E0801).

### 8.2 Error unions
`E!T` is "either an error of set `E` or a value of `T`". `!T` (no set) means **inferred** error set and is allowed only on private functions (E0802 on `pub`). Exception: `main` may use `!T` (**Q11**, accepted: the decisions' example has `pub fn main(...) !void`).

```
pub fn load(fs: Fs, path: &str) LoadError!User { ... }   // ✓
pub fn load2(fs: Fs, path: &str) !User { ... }           // ✗ E0802 pub fn must list its error set
fn helper() !i32 { ... }                                 // ✓ inferred
```
Return an error with `return error.NotFound(path: p)` (the set is taken from the expected type) or `return LoadError.PermissionDenied`. Inside a function returning `E!T`, a bare value of `T` is implicitly wrapped as success, and returning (or yielding as the body's value) a value whose type is an error set in `E` is an error return. If `T` is itself an error-set type (`E1!E2`), a value of a set named in `E1` is an error return and a value of `E2` is success; when the sets overlap, write `ok(v)` to force success.

### 8.3 `try`
`try e` evaluates `e`; if any error-union-typed call in `e` produces an error, the current function returns that error (coerced into the function's error set, E0803 if not a subset); otherwise the success value is used. `try` covers every error-union-producing call in its operand's postfix chain, so `try load(fs, p).filter(f)` unwraps `load(...)` before calling `.filter` (**Q12**, accepted: Swift-style coverage resolves the decisions' example). `try` is only valid in functions returning an error union (E0804).

### 8.4 Handling errors
`catch` (**Q13**, decided) handles an error inline, Zig-style:
- `e catch fallback`: if `e: E!T`, evaluates to the success value, or to `fallback` (evaluated lazily, only on error) for any error. `fallback` must have type `T` or diverge (`never`): `let n = parse(s) catch 0`, `let f = fs.open(p) catch return error.Missing`.
- `e catch err => body`: binds the error (`err: E`) in `body`, an expression or block that must produce a `T` or diverge (`return`, `panic`, `break`, `continue`).
- Result type `T`. The left operand must be an error union (E0805 otherwise). Like `try`, `catch` covers every error-union call in its left operand's postfix chain; the first error short-circuits to the handler, and temporaries created by the skipped part of the chain are dropped before the handler runs.
- Precedence: looser than every binary operator including `??`, tighter than `=>`, left-associative: `a ?? b catch c` is `(a ?? b) catch c`; `parse(s) catch 0 + 1` is `parse(s) catch (0 + 1)`. `x catch y catch z` is `(x catch y) catch z` and requires the result type `T` of `x catch y` to be an error union (E0805 otherwise).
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
Patterns on `E!T`: `ok(p)` matches success, `error.Case(...)` matches one case, `error e` binds any error. `x!` unwraps or panics. `??` is not defined on error unions; use `catch`.

### 8.5 `defer` and `errdefer`
`defer stmt` runs when the enclosing block exits by any path (normal, `return`, `break`, `try` propagation). `errdefer stmt` runs only when the **function** exits via an error return. Multiple defers run in reverse order. `errdefer |e| stmt` binds the error. Defers do not run on panic, so resources owned outside the process arena (C handles from `@extern`, OS file descriptors held by C code) leak; the runtime closes std `File`s of the dead process. A `defer` inside a loop body runs at the end of each iteration. An `errdefer` inside a loop body (or any inner block) is registered when reached and stays armed until the function exits, so on an error return every `errdefer` registered in earlier iterations runs, in reverse order; on normal exit of its block it is discarded.
```
fn openBoth(fs: Fs) !(File, File) {
    let a = try fs.open("a")
    errdefer a.close()
    let b = try fs.open("b")       // if this fails, a.close() runs
    (a, b)
}
```

---

## 9. Optionals [M1]

`T?` is either a value of `T` or `null`. There is no other null; non-optional types can never be null.
- `x ?? d`: value of `x` if present else `d` (lazy). `d` may be a diverging expression: `let u = find(id) ?? return error.NotFound`.
- `x?.f` / `x?.m()`: member access that yields `null` if `x` is null; the result type is optional (flattened: `T??` does not exist).
- `x!`: unwrap or panic.
- Smart casts: after `if x != null { ... }`, or after `if x == null { return }`, `x` has type `T` in the guarded region, provided `x` is a **local** binding (`let`, or a `var` not reassigned or mutably borrowed in between). Field paths are not smart-cast; bind them first with `if let`.
- On a borrowed optional (`&T?`), `??`, `?.` and `if let` yield borrows (`&T`), never moving out.
```
fn label(u: &User) String {
    let email = &u.email ?? return "anonymous".toString()   // email: &String
    "user ${email}"
}
if let e = &u.email { send(e.clone()) }   // ✓ no move out of the borrow
```

---

## 10. Capabilities [M1: Fs, Env, Clock, Stdio; M2: Spawn; Later: Net, Random fully]

Effects are values. **Safe** code has no ambient authority: opening files, reading env vars, reading the clock, network, randomness, and spawning processes all require a capability value. `unsafe` blocks and `@extern` functions bypass capabilities (C can do anything). Dependencies are therefore confined: a dependency package may contain `unsafe` or `@extern` only if the **root** package's `mobius.toml` approves it in `[unsafe] allow` (§15, E1502 otherwise). This applies to every package in the dependency graph, direct or transitive; a dependency's own `[unsafe]` section is ignored. Approvals are keyed by source **and commit** (git URL + commit as recorded in `mobius.lock`), not package name: a changed commit needs a new approval. Any mismatch between lock, resolved graph and approvals fails closed with E1502; the toolchain never rewrites the lock to make them agree. By default, a dependency's `fn parse(s: &str)` that takes no capabilities cannot read files or secrets. `mobius check` reports which dependencies use `unsafe`.

```
pub struct Caps {
    pub fs: Fs, pub env: Env, pub clock: Clock, pub stdio: Stdio,  // M1
    pub spawn: Spawn,                                              // M2
    pub net: Net, pub random: Random,                              // Later
}
pub fn main(caps: Caps) !void { ... }
```
- `main` takes either no parameters or one `Caps` parameter. The runtime constructs `Caps`.
- Capabilities are copy types and cannot be constructed by user code outside `unsafe` (E1001). They may be passed, stored in structs, and sent in messages.
- Signatures show effects: `fn fetchPrices(net: Net, url: &str) NetError!List<Price>`.
- Attenuation [Later]: `fs.subdir("data")` returns an `Fs` restricted to a directory; `net.onlyHost("api.x.com")`.
- `print(s)` / `eprint(s)` are ambient for convenience (**Q14**, accepted); all other I/O goes through `caps.stdio`.
- Tests receive capabilities via `test` blocks' `caps` binding (§17).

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
            Get(reply) => reply.send(n),
            Stop => return,
        }
    }
}

pub fn main(caps: Caps) !void {
    let pid = caps.spawn.start(counter, start: 0)     // Pid<CounterMsg>
    pid.send(Inc(5))
    let r = caps.spawn.replyBox<i64>()            // one-shot inbox for the reply
    pid.send(Get(r.pid))
    print("${try r.recv(timeout: 1.seconds)}")
}
```
- `Pid<M>` is a copy handle. `send` moves the message; it never blocks (unbounded mailbox) and silently drops if the process is dead.
- Messages and spawn arguments must be **sendable**: owned, containing no borrows (E0704) and no raw pointers `*T`/`*mut T` (E0710). A pointer-carrying value is never `Sendable`, even inside `unsafe`: `send`, `spawn.start`, and every generic `T: Sendable` path reject it. The only way to send one is the explicit `unsafe { pid.sendUnchecked(v) }`, with signature `unsafe fn sendUnchecked(self: Pid<M>, msg: M) void` on `Pid<M>`; calling it outside `unsafe` is E1601. It skips only the `Sendable` check for that message, so it also accepts a pointer-carrying value or an erased `dyn T` without `Sendable`, but it still rejects any borrow-carrying value (E0704); the programmer must then guarantee the pointed-to memory outlives every use by the receiver (it is not in the sender's arena) and that no data race occurs. Ownership moves to the receiver's arena (deep copy into the receiver's allocator at the boundary; implementation detail).
- `inbox.recv() M`, `inbox.recv(timeout: d) TimeoutError!M`, `for msg in inbox`.

### 12.2 Links, monitors, exit signals
- `caps.spawn.startLinked(f, ...)`: if either process dies abnormally (panic or error return from the body), the other is killed, unless it traps exits.
- `caps.spawn.monitor(pid, reason => MyMsg.WorkerDown(reason))`: when `pid` ends, the mapping function's result is delivered into the monitoring process's own typed mailbox. This keeps one message type per process.
- `ExitReason = enum { Normal, Panic(msg: String), Error(desc: String), Killed }`.
- `pid.kill()`.

### 12.3 Supervisors
`std.process.Supervisor` restarts children per strategy (`OneForOne`, `OneForAll`, `RestForOne`) with intensity limits (`maxRestarts` in `period`).
```
let sup = caps.spawn.supervisor(strategy: OneForOne, maxRestarts: 3, period: 5.seconds)
sup.child("counter", counter, start: 0)         // same (fn, args) form as spawn.start
```

### 12.4 Determinism [Later]
`mobius test --deterministic` runs processes on a single seeded scheduler for reproducible interleavings.

---

## 13. Generics [M2]

```
fn max<T: Ord>(a: T, b: T) T = if a > b { a } else { b }
struct Pair<A, B> { first: A, second: B }
impl<T: Display> Display for List<T> { ... }
max(3, 7)                                   // ✓ copy values
max("a".toString(), "b".toString())         // ✓ owned Strings
max<&str>("a", "b")                         // ✗ E1302 borrow-carrying type argument
let p: Pair<&str, i64> = ...                // ✗ E1302
```
- Every type parameter carries an implicit **no-borrow** bound: a type argument may not be a borrow or borrow-carrying type (§7.2), E1302. The single exception is the item type of the built-in std iterator types (`Iter<&T>`, §7.7), which are themselves non-escapable. This keeps borrows out of generic containers (`List<&User>` is an error). Workarounds: store indexes or `Id<T>` handles, clone into owned values, or write a non-generic function that takes borrows (`fn longerName(a: &User, b: &User) bool`).
- Type parameters are checked at the definition against their bounds: using a method not provided by the bounds is E1301 (no post-instantiation errors).
- Monomorphized. Layout sharing of instantiations with identical layout [M3].
- Type arguments are usually inferred; write them explicitly as `max<i32>(a, b)` (§2.2).
- `dyn Trait` for runtime dispatch (§6.4).
- `comptime` parameters: `fn zeros(comptime n: usize) [n]f64`.

---

## 14. comptime [M3; `const` evaluation of literals and arithmetic: M1]

- `const NAME = expr` and `comptime { ... }` blocks evaluate at compile time.
- `comptime` parameters must be known at compile time and may be types (`comptime T: type`) or values.
- Comptime code may call any function whose body is comptime-evaluable: no I/O, no capabilities, no `unsafe`, no process operations (E1401). Evaluation has a step limit (default 10,000,000 steps) and a memory cap (default 256 MiB); E1402 when either is exceeded. "No I/O" also means comptime code cannot embed or import files or read environment variables.
- Comptime reflection (the only reflection): `@typeInfo(T)` returns field/case descriptions; there is no runtime reflection.
- Code generation: a comptime function may return a type or functions. `@derive(Debug, Eq, Hash, Clone)` on a struct/enum calls std comptime derive functions. No macros.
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
sqlite = { git = "https://github.com/x/sqlite.mob", tag = "v1.2.0" }
[unsafe]
allow = [                          # root package only (§10); keyed by source + commit
  { git = "https://github.com/x/sqlite.mob", commit = "3f9c2e1a7b..." },
]
```
- `mobius.lock` pins exact commits; each `[unsafe] allow` entry must match a locked (git URL, commit) pair exactly. No hosted registry.
- Entry point: `src/main.mob` with `pub fn main`. Package root is `src/`.

---

## 16. Unsafe and C interop [M1: unsafe+extern fn; Later: header import]

- `unsafe { ... }` permits raw pointer types `*T`/`*mut T`, dereference, pointer arithmetic, casts between pointers and integers (`p as usize`, `n as *u8`; E1601 outside `unsafe`), and calls to `@extern` functions.
- Values carrying raw pointers are never `Sendable` (E0710), including escaping closures that capture them and `dyn` values built from them; `unsafe` does not change this. The only way to send one is `unsafe { pid.sendUnchecked(v) }` (§12.1), with the programmer responsible for the pointee's lifetime and for freedom from data races.
- `@extern("C") fn strlen(s: *u8) usize` declares a C function.
- Pointer arithmetic traps if the address computation overflows; dereferencing an invalid pointer is undefined behaviour and the programmer's responsibility.
- [Later] `import c "sqlite3.h"` imports declarations directly from a C header (via clang).
- Safety rules (ownership, bounds checks) still apply to safe values inside `unsafe` blocks.

---

## 17. Testing [M1; property tests M3]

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
- A test fails if it panics or returns an error. `assertEq(a, b)` requires `Eq`. Floats support `==` with IEEE-754 semantics but do not implement `Eq` (NaN), so they cannot be `assertEq` arguments or map keys; compare with a tolerance.
- `mobius test [filter]` runs tests whose name contains `filter`; each test runs in its own process.
- [M3] Contracts: `requires expr` / `ensures expr` (with `result` bound in `ensures`) checked in debug builds; `test "p" for (x: i32, y: i32) { ... }` property tests with generated inputs.

---

## 18. Standard library summary [M1 core; rest per module]

| Module | Contents |
|---|---|
| `std.core` (prelude) | primitives, `String`, `List`, `Map`, `Set`, `print`, `panic`, `assert`, `assertEq`, built-in traits |
| `std.fs` [M1] | `Fs.open/create/readToString/writeString/listDir/remove`, `File.read/write/close` |
| `std.io` [M1] | `Reader`, `Writer`, `Stdio.out/err/in` |
| `std.env` [M1] | `Env.get(name) String?`, `Env.args() List<String>` |
| `std.time` [M1] | `Clock.now()`, `Instant`, `Duration` (`5.seconds`, `200.millis`) |
| `std.json` [M1] | `json.parse(&str) JsonError!Value`, `json.stringify`, `Value` enum; typed decode with derive [M3] |
| `std.arena` [M1] | `Arena<T>`, `Id<T>` |
| `std.process` [M2] | `Inbox`, `Pid`, `Supervisor`, `ExitReason` |
| `std.random` [Later] | `Random.int(range)`, seeded RNG |
| `std.http` [Later] | HTTP client over `Net` |

---

## 19. Toolchain [M1 unless noted]

One binary, `mobius`:
| Command | Purpose |
|---|---|
| `mobius build [--release]` | compile to native executable via C (clang/gcc) into `target/` |
| `mobius run [-- args]` | build and run |
| `mobius test [filter]` | build and run tests |
| `mobius check [--json]` | type/borrow check without codegen |
| `mobius check --explain E0701` | long-form explanation of an error code |
| `mobius query type-at FILE:LINE:COL` / `defs NAME` / `callers NAME` | semantic queries (M1: `type-at`; rest M2) |
| `mobius rename FILE:LINE:COL NEW` [M2] | safe rename |
| `mobius fmt [--check]` [M3] | the formatter; zero options |
| `mobius doc` [M2] | generate docs from `///` |
| `mobius deps fetch/update` [M2] | git-URL dependencies + lockfile |
| `mobius mcp` [M3] | MCP server exposing check/query/rename |
| `mobius --version` | print version |

Exit codes: 0 success, 1 diagnostics with errors, 2 usage error, 101 program panic. A compiled program exits 0 when `main` returns normally; when `main` returns an error it prints the error's `Debug` form to stderr and exits 1.

Build modes: debug (default) and release; both trap on overflow. Generated C uses `#line` directives mapping to `.mob` sources and contains no reliance on C undefined behaviour.

Editions: from 1.0, `edition = "2027"` etc. in `mobius.toml`. Before 1.0 there are no stability promises. Language changes go through a GitHub issue plus design note approved by the owner.

Performance targets: incremental re-check after a one-function edit in milliseconds; 100k-line debug build < 10 s (checked in CI).

---

## 20. Diagnostics [M1]

### 20.1 Codes
Every diagnostic has a stable code: `E` + 4 digits (errors), `W` + 4 digits (warnings). Ranges: `E00xx` syntax, `E01xx` literals, `E03xx` bindings/functions, `E04xx` types, `E05xx` patterns, `E06xx` methods/traits, `E07xx` ownership/borrows, `E08xx` errors, `E10xx` capabilities, `E13xx` generics, `E14xx` comptime, `E15xx` modules, `E16xx` unsafe. Codes are never reused.

Security-relevant codes (this table lists security codes only):

| Code | Meaning |
|---|---|
| E0703 | borrow in a field or element (incl. owned `dyn` from a borrow-carrying source) |
| E0704 | non-sendable message (incl. `dyn` without `Sendable`, and borrows passed to `sendUnchecked`) |
| E0705 | escaping capture of a borrow or non-escaping closure |
| E0710 | raw pointer in a value required to be `Sendable` (send it only via `unsafe { pid.sendUnchecked(v) }`) |
| E0711 | manual `impl Sendable` |
| E1301 | generic body uses an operation not provided by its bounds (incl. sending `T` without `T: Sendable`) |
| E1302 | borrow-carrying generic type argument (except std iterator item types, §7.7) |
| E1502 | `unsafe`/`@extern` in a package not in the root `[unsafe] allow` |
| E1601 | pointer/integer cast, or `sendUnchecked` call, outside `unsafe` |

Other codes with fix-its referenced above (not security-relevant; codes are defined where they are used):

| Code | Meaning | Fix-it |
|---|---|---|
| E0712 | owned value passed where `&T`/`&mut T` is expected (§7.2) | insert `&` / `&mut` |
| E0805 | `catch` on a value that is not an error union, incl. `try a catch b` (§8.4) | remove `try` (when present) |
| E0713 | borrow of a temporary used after its statement (§7.2) | bind the temporary to a local |
| E0403 | operator on borrows of a non-copy type without an `impl` for `&T` (§6.3) | clone the operands |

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
  "summary": { "errors": 1, "warnings": 0 }
}
```
- Lines and columns are 1-based; `col` counts Unicode scalar values; `offset` is a 0-based byte offset. `end` is exclusive.
- `severity`: `error | warning | note`.
- `applicability`: `machine-applicable` (safe to apply automatically), `maybe-incorrect`, `has-placeholders`.
- Edits within one fix never overlap and are applied together.
- Without `--json`, the same diagnostics are rendered for humans (ariadne/codespan style).

---

## 21. Design questions (resolved)

The owner accepted the provisional resolutions of Q1–Q7, Q9–Q12 and Q14, and decided Q8 and Q13 as below.

| # | Topic | Resolution (accepted unless marked decided) |
|---|---|---|
| Q1 | Line continuation | A line also continues if the next line starts with `.`/`?.` (method chains) |
| Q2 | `str` vs `&str` | `&str` is canonical; `str` in type position is an alias |
| Q3 | Mutable slices | No `[]mut T`; mutate through `&mut List<T>` / `&mut [N]T` |
| Q4 | `data struct` before derive | M1 `data` derives `Eq` + `Debug` built in; full derive in M3 |
| Q5 | Omitted return types | Allowed only on private `= expr` functions |
| Q6 | Which user types copy | None; only primitives, `&T`, capabilities, `Id<T>`, `Pid<M>`, `Duration`, `Instant`, and arrays/tuples of copy types |
| Q7 | Optional patterns | `null` pattern + plain binding in `if let`; no `Some` |
| Q8 | Call-site borrows | **Decided:** explicit `&x`/`&mut x` at call sites (E0712 with fix-it); method receivers implicit |
| Q9 | Escaping closures | Function-typed parameters are non-escaping unless typed `escaping fn(...)` |
| Q10 | Optional borrow spelling | `(&T)?` |
| Q11 | `pub fn main` with `!void` | `main` is exempt from the listed-error-set rule |
| Q12 | `try` scope in chains | `try` covers every error-union call in its operand chain |
| Q13 | Handling errors | **Decided:** Zig-style `e catch fallback` / `e catch err => body` (§8.4), plus `match` with `ok(..)` / `error.Case` / `error e` patterns |
| Q14 | `print` without capability | `print`/`eprint` are ambient; other I/O needs `Stdio` |
