//! The registry of stable diagnostic codes (spec §20.1). Codes are never
//! reused; the table is sorted by code.

pub struct CodeInfo {
    pub code: &'static str,
    pub title: &'static str,
    pub explain: &'static str,
}

/// Codes that must never be emitted again.
pub const RETIRED: &[&str] = &["E0710", "E1401", "E1502", "E1601", "E1713"];

/// Every code this compiler can emit, sorted.
pub const CODES: &[CodeInfo] = &[
    CodeInfo {
        code: "E0001",
        title: "unexpected token",
        explain: "The parser found a token that cannot appear here. The message names what was expected. \
Unary `+` does not exist, so a line such as `+ b` is not an expression.",
    },
    CodeInfo {
        code: "E0002",
        title: "non-associative operators chained",
        explain: "Comparison operators (`== != < <= > >=`) and ranges (`..`, `..=`) do not chain: `a < b < c` \
is rejected. Write `a < b && b < c`. A generic call needs its closing `>` directly before `(`, so \
`a < b > (c)` is also a chained comparison (spec §2.2).",
    },
    CodeInfo {
        code: "E0003",
        title: "line starts with a binary operator",
        explain: "A newline ends a statement unless the line ends with an operator, `,`, `(`, `[`, `{`, `.`, \
`?.`, `=>` or `:`, or the next line starts with `.` or `?.` (spec §1.3). A line that starts with a \
binary operator (including `-`, `&`, `&mut`, `catch`, `??`, `|>` and `=`) after a complete statement \
is rejected rather than parsed as a new statement. Fix: move the operator to the end of the previous \
line. A statement that starts with prefix `-` or `&` is written in parentheses: `(-x).max(x)`.",
    },
    CodeInfo {
        code: "E0004",
        title: "assignment used as an expression",
        explain: "Assignment (`=`, `+=`, ...) is a statement and has no value (spec §2.3). Use a block where \
an expression is required: `xs.forEach(x => { total += x })`.",
    },
    CodeInfo {
        code: "E0005",
        title: "pipe into something that is not a call",
        explain: "`x |> f(a)` is `f(x, a)`: the right operand of `|>` must be a call. Write `x |> f()` \
instead of `x |> f` (spec §2.1).",
    },
    CodeInfo {
        code: "E0006",
        title: "semicolon",
        explain: "Mobius has no semicolons; a newline ends a statement (spec §1.3). Remove the `;`, and put \
two statements on separate lines.",
    },
    CodeInfo {
        code: "E0007",
        title: "`->` before a return type",
        explain: "The return type follows the parameter list directly: `fn add(a: i64, b: i64) i64`. \
There is no `->` (spec §2).",
    },
    CodeInfo {
        code: "E0008",
        title: "`::` path separator",
        explain: "Paths use `.`: `std.json`, `Shape.Circle`, `List<i32>.new()` (spec §2, §15).",
    },
    CodeInfo {
        code: "E0009",
        title: "`mut` binding",
        explain: "Mutable bindings use `var`: `var count = 0` (spec §3). A mutable receiver is written \
`self: &mut Self` and a mutable parameter `var x: T`.",
    },
    CodeInfo {
        code: "E0010",
        title: "postfix `?` on an expression",
        explain: "Errors propagate with the prefix `try`: `let n = try parse(s)` (spec §8.3). A postfix \
`?` exists only in types (`T?`), and `?.` is optional chaining.",
    },
    CodeInfo {
        code: "E0011",
        title: "unclosed delimiter",
        explain: "A `(`, `[` or `{` has no matching closing delimiter before the end of the file or \
of the enclosing construct.",
    },
    CodeInfo {
        code: "E0012",
        title: "invalid character",
        explain: "The character cannot start any token. Source files are UTF-8 (spec §1.1); identifiers \
start with a Unicode XID_Start character or `_` (spec §1.4).",
    },
    CodeInfo {
        code: "E0013",
        title: "nesting too deep",
        explain: "An expression, type or pattern nests more than 128 levels deep. The parser stops there \
to bound its stack use. Split the expression with `let` bindings or helper functions.",
    },
    CodeInfo {
        code: "E0014",
        title: "optional syntax",
        explain: "Mobius has no null and no optional types, so `T?`, `??` and `?.` are not syntax. \
A value that may be missing is an `Option<T>`, an ordinary enum with the cases `Some(value)` and `None`, \
handled with `match` (spec §9). The fix for `T?` rewrites it to `Option<T>`.",
    },
    CodeInfo {
        code: "E0101",
        title: "literal out of range",
        explain: "An integer literal does not fit its type. Without a known type, a literal above \
u128's maximum never fits (spec §1.5).",
    },
    CodeInfo {
        code: "E0102",
        title: "unterminated string or character literal",
        explain: "A string, template, raw string or character literal has no closing quote. Ordinary \
string literals end on the same line; use a raw string `\"\"\"...\"\"\"` for several lines (spec §1.5).",
    },
    CodeInfo {
        code: "E0103",
        title: "invalid escape sequence",
        explain: "Valid escapes are `\\n \\t \\r \\0 \\\\ \\\" \\' \\$` and `\\u{...}` with 1 to 6 hex digits \
naming a Unicode scalar value (spec §1.5).",
    },
    CodeInfo {
        code: "E0104",
        title: "invalid character literal",
        explain: "A character literal holds exactly one Unicode scalar value or escape: `'a'`, `'\\n'`. \
Use a string literal for text (spec §1.5).",
    },
    CodeInfo {
        code: "E0105",
        title: "malformed number literal",
        explain: "Number literals are decimal, `0x` hex, `0o` octal or `0b` binary integers with optional \
`_` separators, or decimal floats `1.5`, `1e9`, `2.5e-3`; a digit must follow the prefix and \
literals have no suffix (spec §1.5).",
    },
    CodeInfo {
        code: "E0301",
        title: "assignment to an immutable binding",
        explain: "`let` binds immutably; re-assigning it (with `=` or a compound `+=`) is rejected. \
Declare the binding with `var` to make it mutable (spec §3). Parameters are immutable unless \
declared `var x: T`. A field or an element cannot be assigned through a `&T`; take `&mut T` \
instead (spec §7.2).",
    },
    CodeInfo {
        code: "E0302",
        title: "name defined more than once",
        explain: "No function overloading: one name per scope (spec §3), and a struct declares each \
field name once and no method may share a field's name (spec §4.5). Rename one of the \
definitions.",
    },
    CodeInfo {
        code: "E0303",
        title: "positional argument after a named argument",
        explain: "Positional arguments come first; once an argument is passed by name, every later \
argument must be named too: `greet(\"Ada\", greeting: \"Hi\")` (spec §3).",
    },
    CodeInfo {
        code: "E0307",
        title: "effectful code where a pure function is required",
        explain: "A default argument is evaluated at each call site, before the callee runs, and \
must be constant or pure: it may not use a capability (`Fs`, `Env`, `Clock`, `Stdio`, `Caps`, or a \
value holding one). Take the capability as an ordinary parameter and let the caller pass it. A \
lambda used as a default is its own function, so its body may use the capabilities it is passed \
(spec §3, §3.1). The same code is reported when an impl's method is not `pure`, or lists more \
effects, where its trait declares the method `pure` (spec §6.2).",
    },
    CodeInfo {
        code: "E0308",
        title: "unknown name",
        explain: "The name, or type name, is not a local binding, a parameter, an item of this file, \
an import, a generic parameter or a built-in. Check the spelling (the fix suggests a close name in scope), declare it with `let`/`var` \
before its use, or import it (spec §3, §15). `Self` is available in functions declared in an \
impl or trait (spec §6.1–§6.2).",
    },
    CodeInfo {
        code: "E0309",
        title: "wrong number of arguments",
        explain: "A call passes more arguments than the function has parameters, or fewer than \
its parameters without a default value (spec §3). The message gives the expected count. The \
same code covers a generic enum type or case with the wrong number of type arguments or payload \
values: `Option<i64, bool>` (`Option` takes 1 type argument), `Some(1, 2)` (spec §4.6).",
    },
    CodeInfo {
        code: "E0310",
        title: "argument or field given more than once",
        explain: "A call passes the same parameter twice (positionally and by name, or by name twice), \
or a struct literal or a struct pattern names the same field twice (spec §3, §4.5, §5.3). Remove one of them.",
    },
    CodeInfo {
        code: "E0311",
        title: "type too large",
        explain: "Each use of a generic enum with new type arguments makes a new type. A type that \
nests more than 32 deep, or a file that needs more than 10,000 such types, is rejected: usually an \
enum whose cases grow their own type arguments, such as `enum E<T> { A(a: E<Option<T>>) }`, which \
has no finite set of types. Generic struct fields that name generic structs more than 32 deep \
are rejected the same way. A tuple with more than 1,024 slots, those of the tuples in it included, \
is rejected too: usually tuples built from copies of a tuple, such as `let b = (a, a)` repeated. \
Use a list or a struct instead (spec §4.6).",
    },
    CodeInfo {
        code: "E0312",
        title: "type alias expands to too large a type",
        explain: "A written type is checked with its aliases written out. One that \
expands past 8,192 parts, 128 levels or 128 nested aliases, or takes more than 65,536 steps to expand, is rejected: \
usually aliases that repeat their argument, such as `type P<T> = (T, T)` nested many times. Name a \
struct instead (spec §4.7).",
    },
    CodeInfo {
        code: "E0313",
        title: "recursive aggregate layout",
        explain: "A struct, enum or error set has no finite size if it contains itself by value, \
whether directly or through other fields or payloads. An owned collection such as `List<Node>` \
can hold recursive values (spec §4.5).",
    },
    CodeInfo {
        code: "E0314",
        title: "type alias refers to itself",
        explain: "An alias is another name for its target, so one that reaches itself, directly or \
through other aliases, as in `type A = List<A>`, names no type. Declare a struct or enum for a \
recursive type (spec §4.7).",
    },
    CodeInfo {
        code: "E0315",
        title: "name not usable as a generic argument",
        explain: "In compile-time code, a local variable is a generic argument only when an earlier \
`let` in the same `comptime` block gives it a literal of the parameter's type, within its range: \
`let size: usize = 4`, then `let b: List<Buffer<size>> = []`. The argument must fill a `comptime` \
value parameter of a declared generic type, written in the type annotation of a `let` or `var` in \
that block, and nothing else in scope may declare the name or the name of the type. Rename the \
other declaration, or move the `let` into the block (spec §14).",
    },
    CodeInfo {
        code: "E0316",
        title: "standard method name declared on a standard type",
        explain: "A program may not declare a method on a standard type under a name that the \
standard library has on that type (spec §6.1). Use another name, or declare the method on a type of \
your own, such as a struct. A distinct type works too, except for `clone`: the built-in one comes \
before a declared one.",
    },
    CodeInfo {
        code: "E0401",
        title: "mismatched types",
        explain: "A value's type differs from the type required here. There are no implicit \
conversions, not even widening: convert integers with `x as T` (spec §4.2). Operands of arithmetic \
and comparisons must have identical types; `!`, `&&`, `||`, `if` and `while` conditions and \
`match` guards need `bool`; `+` is not defined on strings (use a template, spec §4.3). String \
literals are `&str`; templates are `String`. A generic enum case must have its type arguments fixed, by an expected type (a `let` \
type, a parameter, a return type, a struct field) or by its payload values: `let x = None`, \
`1 + None`, `None == None` and `One(1)` for `enum P<A, B> { Both(a: A, b: B), One(a: A) }` are \
errors; `let x: Option<i64> = None`, `Some(1)`, `if b { Some(1) } else { None }` and `o == None` are not (spec §4.6, §9). \
Where `never` is expected, every path must diverge (spec §2.3).",
    },
    CodeInfo {
        code: "E0404",
        title: "missing field in struct literal",
        explain: "A struct literal must give every field that has no default value, unless a `...old` \
spread fills the remaining fields from another value of the same struct (spec §4.5).",
    },
    CodeInfo {
        code: "E0418",
        title: "invalid JSON field mapping",
        explain: "`@json(\"key\")` takes one non-empty string literal, at most once per field, and only on a \
struct with `@derive(Json)`. JSON keys must be unique after renaming, so one field cannot be written \
through another field's name. Unknown field attributes are errors, and `@derive(Json)` refuses \
capability, `Pid` and `Inbox` fields (spec §4.5). Status: the checker does not emit E0418 yet; \
the parser accepts field attributes.",
    },
    CodeInfo {
        code: "E0501",
        title: "non-exhaustive match or invalid enum pattern",
        explain: "Every `match` must handle every value of what it matches (spec §5.2). \
The message names missing patterns and the fix inserts arms for them, all at once for an owned enum \
and otherwise one at a time. A match that is too large to check needs a last arm `_`. The same code covers a pattern that \
cannot match the enum: an unknown case name, a payload with the wrong number of fields, or a \
struct, tuple or slice pattern. It is also reported for a case name where every value has to match, \
as in `let A = t` (spec §5.3).",
    },
    CodeInfo {
        code: "E0503",
        title: "missing fields in struct pattern",
        explain: "A struct pattern must name all fields or end with `..` to ignore the remaining fields (spec §2).",
    },
    CodeInfo {
        code: "E0603",
        title: "trait method missing from an impl",
        explain: "An `impl Trait for Type` of a trait declared in the program has every method of \
the trait that has no default body (spec §6.2).",
    },
    CodeInfo {
        code: "E0604",
        title: "method not declared by the trait",
        explain: "An `impl Trait for Type` has only methods that the trait declares. Declare the \
method in the trait, or move it to an `impl Type` block (spec §6.2).",
    },
    CodeInfo {
        code: "E0605",
        title: "method does not match the trait",
        explain: "A method of an `impl Trait for Type` has the signature the trait declares, with \
`Self` replaced by the type and the trait's type parameters by the impl's arguments: the same type \
parameters and bounds, receiver, parameter types and result. Type parameters may have other names, \
a bare `self` is `self: Self` and an omitted result is `void`. An `= expr` body writes its result \
type (spec §6.2).",
    },
    CodeInfo {
        code: "E0701",
        title: "use of moved value",
        explain: "Assignment, argument passing, returning and capturing move a value that is not copy \
(spec §4.9: primitives, `&T`, capabilities and a few std handles copy; every struct, enum, `String` \
and list moves). After the move the old binding cannot be used, not even borrowed. A value moved \
on one branch of an `if` or `match` is moved after the branches join, and a value moved inside a \
loop body is moved on the next iteration. A `defer` or `errdefer` body runs at exit, so it cannot \
use a value moved before then. A partial move (`let n = u.name`) leaves the other fields usable but \
not `u` as a whole. Assigning a new value makes the binding usable again. Fix: clone at the move \
(`let b = a.clone()`), or borrow instead (`f(&a)`). When the checker does not know a value's type \
it treats the value as moved and says so (spec §7.1).",
    },
    CodeInfo {
        code: "E0702",
        title: "move out of a borrow",
        explain: "A borrow (`&T`, `&mut T`, `self: &Self`) does not own its value, so a non-copy field \
cannot be moved out of it: `let n = r.name` where `r: &User` is rejected. A `&T` cannot be given \
where an owned `T` is needed either: `own(u)` is rejected when `u: &User` and `own` takes a `User`. An element cannot be moved out of its \
collection by index either: `let u = xs[0]` is rejected when the elements do not copy. The same holds for a \
lambda's captures: a lambda passed straight to a function parameter only borrows them, and any \
lambda may run more than once, so its body cannot give a captured value away. Fix: clone \
(`r.name.clone()`, `own(u.clone())`) or borrow (`&r.name`) (spec §7.1, §7.6).",
    },
    CodeInfo {
        code: "E0703",
        title: "borrow in a field or element",
        explain: "The spec prohibits borrow types (`&T`, `&mut T`, `[]T` or `&str`) and \
borrow-carrying types, including borrow-carrying iterators, in struct fields, enum or error \
payloads, `List`, `Map` or `Set` element types, and type arguments of declared generic structs or \
enums, including through a `type` alias. In a `const`, the only permitted borrow is an `&str` \
string literal. The current checker reports E0703 for violations in only some statically checked \
positions. A collection element or a `const` cannot be a \
non-escaping `fn` either. Store an owned type such as `String` or `List<T>`, and for a function \
element use `escaping fn(..)`, which owns its captures (spec §7.2).",
    },
    CodeInfo {
        code: "E0705",
        title: "escaping lambda captures a borrow",
        explain: "A lambda that escapes its function (returned, also inside a returned iterator \
adapter, stored in a struct field, or passed to an `escaping fn` parameter) owns its captures, so \
it cannot capture a borrow of a local, borrow a local with `&`, or capture a non-escaping function. \
The only borrow it may carry is the parameter the function's result is tied to (spec §7.6). \
Fix: copy or clone the value into the lambda, or keep the lambda local.",
    },
    CodeInfo {
        code: "E0706",
        title: "returned borrow has no single source",
        explain: "A function may return a borrow-carrying type (`&T`, `[]T`, `&str`, `Iter<..>`, a \
non-escaping `fn`) only if it has exactly one borrow-carrying parameter, counting `self`; the \
result is tied to it. With none, it may return `&str` only if every returned value is a string \
literal (spec §7.3). Fix: return an owned type such as `String` or `List<T>`.",
    },
    CodeInfo {
        code: "E0707",
        title: "borrow outlives its owner",
        explain: "A borrow of a local (or of a temporary) cannot leave the local's scope: returning \
`&u` for a local `u`, returning `xs.get(0)` for a local list, or keeping a borrow in an outer \
binding that is used after the borrowed binding's block ends (spec §7.3, §7.5). Fix: return an \
owned value, borrow from a parameter, or declare the owner in the outer scope.",
    },
    CodeInfo {
        code: "E0708",
        title: "place used while mutably borrowed",
        explain: "While a `&mut` borrow of a place is live, the place cannot be read, written, moved \
or borrowed again, also not through another `&mut` (spec §7.4). A borrow is live from where it is \
made to its last use, also on a later loop iteration. Method results such as `xs.getMut(0)` and \
`xs.iterMut()` borrow their receiver mutably. Fix: finish using the borrow first.",
    },
    CodeInfo {
        code: "E0709",
        title: "place mutated or moved while borrowed",
        explain: "While a `&` borrow of a place is live, the place cannot be assigned, mutated (by \
a method taking `&mut self`, such as `push`), borrowed `&mut` or moved (spec §7.4). Results of \
`iter`, `get`, `first` and similar methods borrow their receiver, so `let r = xs.get(0)` keeps \
`xs` borrowed while `r` is used. Disjoint fields may be borrowed independently; an index borrows \
the whole collection. Fix: finish using the borrow first, or clone the value.",
    },
    CodeInfo {
        code: "E0712",
        title: "owned value passed to a borrow parameter",
        explain: "A parameter of type `&T` or `&mut T` must be passed an explicit borrow: \
`total(&prices)`, `addTax(&mut prices)` (spec §7.2). Only a method receiver is borrowed \
implicitly. A value that is already a borrow is passed as is. The fix inserts `&` or `&mut`.",
    },
    CodeInfo {
        code: "E0713",
        title: "borrow of a temporary used after its statement",
        explain: "`&` applied to a temporary (`&make()`), or a method that borrows a temporary \
receiver (`makeList().iter()`, `makeUser().name()`), borrows it only until the end of the \
statement; there is no lifetime extension (spec §7.2). Fix: bind the temporary to a local first, \
then borrow the local.",
    },
    CodeInfo {
        code: "E0801",
        title: "error sets in a union share a case name",
        explain: "Error sets compose with `|`: `LoadError | FsError` is the union of their cases, so \
no case name may appear in two of the sets (spec §8.1). Rename one of the cases.",
    },
    CodeInfo {
        code: "E0802",
        title: "inferred error set outside a private function's return type",
        explain: "`!T` (no set before `!`) infers the error set from the body. Only a private \
function, or `main`, may do that in its return type; a `pub fn` must list its sets: \
`pub fn load(fs: Fs) LoadError!User` (spec §8.2). `!T` anywhere else (a parameter, a `let` type, \
a field, a function type) has no body to infer from and is rejected too.",
    },
    CodeInfo {
        code: "E0803",
        title: "`try` on an error set the function does not return",
        explain: "`try e` returns `e`'s error from the current function, so every error set of \
`e` must be one of the sets in the function's return type `E!T` (spec §8.3). Add the set \
(`LoadError | FsError!T`) or handle the error with `catch` or `match`. `try` on a `!T` value inside \
a function with a named set is also E0803: the inferred set is not computed yet, so its errors \
could lie outside the named set.",
    },
    CodeInfo {
        code: "E0804",
        title: "`try` outside a function returning an error union",
        explain: "`try` propagates an error to the caller, so it is only valid in a function whose \
return type is an error union `E!T` or `!T` (spec §8.3). Handle the error in place with `catch` \
or `match`, or change the return type.",
    },
    CodeInfo {
        code: "E0805",
        title: "`catch` on a value that is not an error union",
        explain: "The left operand of `catch` must be an error union (spec §8.4). `try a catch b` is \
`(try a) catch b`, whose left side is no longer a union; the fix removes `try`. `x catch y catch z` \
needs the result of `x catch y` to be an error union itself.",
    },
    CodeInfo {
        code: "E0806",
        title: "`catch` swallows the error",
        explain: "A `catch` must handle the error: produce a fallback value, diverge (`return`, \
`panic`, `break`, `continue`), or use the bound error (log, wrap or rethrow it). `catch _ => {}`, \
`catch {}` and `catch ()` discard it, as does any handler on an `E!void` operand that neither \
diverges nor uses the bound error; `let _ = e` or a bare `e` statement does not count as a use \
(spec §8.4).",
    },
    CodeInfo {
        code: "E0807",
        title: "error union discarded unhandled",
        explain: "A call that returns an error union may fail, and its error cannot be dropped: \
`f()` as a statement and `let _ = f()` are rejected (spec §8.4). Use `try f()`, `f() catch ...`, \
`match f() { ... }`, or `f()!` to panic on error.",
    },
    CodeInfo {
        code: "E0808",
        title: "`errdefer` outside an error-union function",
        explain: "`errdefer` runs only when the function returns an error, so it is allowed only \
in a function whose return type is an error union `E!T` or `!T`. Use `defer` for cleanup that runs \
on every exit (spec §8.5).",
    },
    CodeInfo {
        code: "E0809",
        title: "control flow cannot leave here",
        explain: "A `defer` or `errdefer` body runs while its block is already exiting, so it may \
not `return`, propagate an error with `try`, or `break`/`continue` a loop outside the body. Handle \
errors inside the body with `catch` (spec §8.5). `break` and `continue` need a loop around them in \
the same function, lambda, default value, constant or test block (spec §2.3). A default argument is evaluated at the call site, \
so it may not `return` or `try` either; a lambda used as a default is its own function and may \
(spec §3).",
    },
    CodeInfo {
        code: "E0810",
        title: "`defer` inside a defer body",
        explain: "A `defer` or `errdefer` body may not register another `defer` or `errdefer`: \
the body runs while its block exits, so the inner defer has nothing left to guard. Write the \
cleanup directly (spec §8.5).",
    },
    CodeInfo {
        code: "E1001",
        title: "capability constructed by user code",
        explain: "Mobius code has no ambient authority: files, environment variables, the clock and \
stdin/stdout/stderr (beyond `print`/`eprint`) are reached only through a capability value (`Fs`, \
`Env`, `Clock`, `Stdio`). Only the runtime creates them: `main(caps: Caps)` and test blocks receive \
`caps`. User code cannot write a literal, call or static member of a capability, of `Caps`, or of a \
handle a capability hands out (`File`, `Reader`, `Writer`). Take the capability as a parameter, \
such as `fn load(fs: Fs, path: &str)`, and call its methods: `fs.readToString(path)` (spec §10).",
    },
    CodeInfo {
        code: "E1002",
        title: "wrong `main` signature",
        explain: "`main` takes either no parameters or one `Caps` parameter, which the runtime \
builds: `pub fn main(caps: Caps) !void`. It cannot ask for a lone capability (`main(fs: Fs)`) or \
any other value. Take `Caps` and pass its fields (`caps.fs`, `caps.env`, ...) on (spec §10).",
    },
    CodeInfo {
        code: "E1403",
        title: "comptime code uses a capability",
        explain: "A `const` is evaluated at compile time, where there are no capabilities, so its type \
and value may not hold one (`const F: Fs`, a struct with an `Fs` field, `List<Fs>`). Pass the \
capability as a parameter, or keep it in a struct value built at run time (spec §10, §14).",
    },
    CodeInfo {
        code: "E1501",
        title: "import cycle between packages",
        explain: "Modules of one package (one directory) may import each other in a cycle, but \
packages may not: if package `app` imports a module of `app.net`, no module of `app.net` (or of a \
package it imports) may import a module of `app`. Move the items both sides need into one package \
(spec §15).",
    },
    CodeInfo {
        code: "E1504",
        title: "unknown module in import",
        explain: "An import names `std.module` (a std module of spec §18) or `package.module`, where \
the package is the manifest name for `src/` plus one segment per subdirectory and the module is a \
`.mob` file in that directory: `import app.users` reads `src/users.mob` of package `app`. A package \
itself cannot be imported, only its modules. Dependencies listed in `mobius.toml` are not fetched \
yet, so their modules do not resolve. A single file checked on its own resolves only std imports; \
check the package directory instead. The import path of a module in a subdirectory \
(`app.net.http` for `src/net/http.mob`) is the current rule of spec §15.",
    },
    CodeInfo {
        code: "E1505",
        title: "item, field or method not visible here",
        explain: "Items, struct fields and methods are private to their module unless marked. \
`pub(pkg)` makes one visible to the other modules of its package (directory); `pub` makes it \
visible everywhere. A struct from another module can be built with a literal only when every one of \
its fields is visible, so a module with private fields controls how its values are made; call a \
constructor function the module exports instead (spec §4.5, §15).",
    },
    CodeInfo {
        code: "E1506",
        title: "invalid module file or directory name",
        explain: "A module's name is its file name without `.mob`, so the file name must be an \
identifier that is not a keyword (`user_store.mob`, not `user-store.mob`), and two modules of one \
package may not differ only in case (`Users.mob` and `users.mob` collide on case-insensitive file \
systems). A directory under `src/` is a package named by its path, so its name follows the same \
rule. Rename the file or directory (spec §15).",
    },
    CodeInfo {
        code: "E1507",
        title: "module imported twice or importing itself",
        explain: "Each module is imported once, under one name: a second import of the same module \
is rejected, even under another `as` name. A module's own items are in scope without an import, so \
a module may not import itself (spec §15).",
    },
    CodeInfo {
        code: "E1508",
        title: "type less visible than the item using it",
        explain: "A type named in an item's signature must be at least as visible as the item: a \
`pub fn` may not take or return a private or `pub(pkg)` type, a `pub` field may not have a private \
type, and a `pub` enum case may not carry one. Otherwise code outside the module would hold values \
of a type it cannot name. Make the type as visible as the item, or the item as private as the type \
(spec §15).",
    },
    CodeInfo {
        code: "E1703",
        title: "`todo()` or `unimplemented()` in a release build",
        explain: "`mobius build --release` refuses a package that still calls `todo()` or \
`unimplemented()`: they panic when reached, and a release build must not ship a known gap. Write \
the missing code, or build without `--release` (spec §21).",
    },
    CodeInfo {
        code: "E1707",
        title: "skipped test not allowed by the trust file",
        explain: "A test ended with `skip(\"reason\")`. Tests cannot be skipped silently: \
`mobius test` exits 1 when any test is skipped, unless the trust file's \
`[project.\"<path>\"] allowSkip` lists it (spec §16, §17). The trust file is not read before M2, \
so in M1 every skipped test fails the run. Make the test pass, or remove it.",
    },
    CodeInfo {
        code: "E1805",
        title: "construct not supported by the code generator yet",
        explain: "The package passes `mobius check`, but it uses something the M1 code generator \
cannot compile yet (the message names it; spec §19 lists the known gaps). `mobius build` stops \
rather than compile it wrongly. Rewrite that part with supported constructs, or keep using \
`mobius check` until the code generator covers it. It is also reported when a capability is used \
where another one is wanted and the checker did not catch it. Pass the capability that is asked for.",
    },
    CodeInfo {
        code: "E1806",
        title: "package has no `main` to build",
        explain: "`mobius build` and `mobius run` compile an executable, which starts at `main`: \
`pub fn main()` or `pub fn main(caps: Caps)` (`pub` is optional), in `src/main.mob` (spec §10, §19). A package without one can \
still be checked with `mobius check`.",
    },
    CodeInfo {
        code: "E1807",
        title: "two tests with the same name",
        explain: "Two `test` blocks of one package have the same name. `mobius test [filter]` \
selects and reports tests by name, so a repeated name would make its results ambiguous. Rename \
one of them (spec §17).",
    },
    CodeInfo {
        code: "E1808",
        title: "command-line usage error",
        explain: "The command line is not valid: an unknown option, a missing or extra argument, \
or a malformed query position. With `--json` it is reported as this diagnostic (with `file` and \
`span` null) and the exit code is 2; without it, the message and usage go to stderr (spec §19, \
§20.3).",
    },
    CodeInfo {
        code: "E1809",
        title: "cannot read the package or write the build",
        explain: "A file or the package could not be read (a missing `mobius.toml`, an unreadable \
file), or the build could not create, link or move its output (a missing linker, a symbolic link \
under `target/`). The message names the file and the reason. Such errors belong to no source \
position, so with `--json` their `file` and `span` are null (spec §19, §20.3).",
    },
    CodeInfo {
        code: "E1810",
        title: "nothing matched",
        explain: "`mobius query type-at` found no typed expression or binding at the position \
(or the position is past the end of the file, or the file has syntax errors and so was not type \
checked), or `mobius test <filter>` matched no test name. Check the position or the filter \
(spec §17, §19).",
    },
    CodeInfo {
        code: "E1811",
        title: "query not implemented yet",
        explain: "The query exists in the design but not in this compiler yet: M1 has \
`mobius query type-at`; `defs` and `callers` arrive in M2 (spec §19). The command fails rather \
than give a partial answer.",
    },
    CodeInfo {
        code: "E1812",
        title: "internal compiler error",
        explain: "The compiler panicked: this is a bug in Mobius, not in your code. With `--json` \
it is reported as this diagnostic (with `file` and `span` null) and the exit code is 101 \
(spec §20.3). Please report it with the input that triggers it.",
    },
    CodeInfo {
        code: "W0502",
        title: "unreachable match arm",
        explain: "A match arm comes after one that already matches all remaining cases. The later \
arm will never be reached; remove it (spec §5.2).",
    },
    CodeInfo {
        code: "W0801",
        title: "error set listed twice in a union",
        explain: "`A | A!T` names the same error set twice; the repeat adds nothing. The fix removes \
it (spec §8.1).",
    },
];

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    CODES
        .binary_search_by(|c| c.code.cmp(code))
        .ok()
        .map(|i| &CODES[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_sorted_unique_wellformed_not_retired() {
        for w in CODES.windows(2) {
            assert!(w[0].code < w[1].code, "{} !< {}", w[0].code, w[1].code);
        }
        for c in CODES {
            let b = c.code.as_bytes();
            assert_eq!(b.len(), 5, "{}", c.code);
            assert!(b[0] == b'E' || b[0] == b'W');
            assert!(b[1..].iter().all(u8::is_ascii_digit));
            assert!(!RETIRED.contains(&c.code), "{} is retired", c.code);
        }
        assert!(lookup("E0003").is_some());
        assert!(lookup("E9999").is_none());
    }
}
