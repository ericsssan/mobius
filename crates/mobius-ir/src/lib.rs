//! Mobius compiler: `mobius-ir`.
//!
//! A checked package is lowered to a small typed tree IR: names are
//! resolved, every expression carries its type, arguments are in parameter
//! order with defaults filled in, implicit coercions (`T` into `E!T`, an
//! error into `E!T`) are explicit, and `for` over a range is a `while`.
//! The code generator (`mobius-codegen`) works only from this IR.
//!
//! Lowering runs only on packages that `mobius check` passes with no
//! errors. It covers the M1 subset the code generator supports; anything
//! else fails with E1805 naming the construct, never a miscompile.

mod lower;

pub use lower::{BuildOptions, TestDecl, discover_tests, lower_package};

/// Exit code of a test executable that ended with `skip("reason")`
/// (spec §17). Nothing else in a built program exits with it: a returned
/// error exits 1 and a panic 101.
pub const SKIP_EXIT: u8 = 77;

/// Name of this compiler component.
pub const COMPONENT: &str = "ir";

pub type Span = std::ops::Range<usize>;
pub type LocalId = u32;
pub type FnId = u32;
/// Names a loop inside its function.
pub type LoopId = u32;

/// A fixed-width integer type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IntTy {
    pub bits: u8,
    pub signed: bool,
}

impl IntTy {
    pub const I64: IntTy = IntTy {
        bits: 64,
        signed: true,
    };

    pub fn min(self) -> i128 {
        if self.signed {
            -(1i128 << (self.bits - 1))
        } else {
            0
        }
    }

    pub fn max(self) -> i128 {
        if self.signed {
            (1i128 << (self.bits - 1)) - 1
        } else {
            (1i128 << self.bits) - 1
        }
    }
}

/// Error sets a value may hold, by index into [`Program::error_sets`];
/// `None` when not known (an inferred `!T`).
pub type Sets = Option<Vec<u32>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Int(IntTy),
    /// A declaration identity and its native integer layout.
    Distinct(usize, String, IntTy),
    Bool,
    /// `&str` and `String`: a pointer and a byte length.
    Str,
    Void,
    Never,
    Struct(u32),
    Enum(u32),
    /// An error value: a case of one of the program's error sets.
    Err(Sets),
    /// `E!T`.
    Union(Box<Ty>, Sets),
    /// A capability or `Caps`, by name: no run-time data. The kinds are told
    /// apart so that none stands in for another where the checker lost a type.
    Cap(&'static str),
    /// A `Writer` from `Stdio`: a file descriptor.
    Writer,
}

impl Ty {
    pub fn is_never(&self) -> bool {
        matches!(self, Ty::Never)
    }
}

#[derive(Clone, Debug)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
}

#[derive(Clone, Debug)]
pub struct CaseDef {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
}

#[derive(Clone, Debug)]
pub struct EnumDef {
    pub name: String,
    pub cases: Vec<CaseDef>,
}

#[derive(Clone, Debug)]
pub struct ErrorSet {
    pub name: String,
    /// Global error case ids ([`Program::error_cases`] index + 1).
    pub cases: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Func {
    /// Unique symbol name.
    pub name: String,
    /// The module it is written in (index into [`Program::files`]).
    pub module: usize,
    pub params: Vec<LocalId>,
    pub locals: Vec<Ty>,
    pub ret: Ty,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    /// Every error case of the program; case id `n` is `error_cases[n - 1]`.
    pub error_cases: Vec<CaseDef>,
    pub error_sets: Vec<ErrorSet>,
    pub funcs: Vec<Func>,
    pub main: FnId,
    pub main_takes_caps: bool,
    pub release: bool,
    /// Per module: its path and the byte offset of each line start, for
    /// panic locations.
    pub files: Vec<(String, Vec<usize>)>,
}

impl Program {
    /// `path:line:col` of a byte offset in module `m`.
    pub fn location(&self, m: usize, offset: usize) -> String {
        let (path, starts) = &self.files[m];
        let line = starts.partition_point(|&s| s <= offset).max(1);
        let col = offset - starts[line - 1] + 1;
        format!("{path}:{line}:{col}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    WrapAdd,
    WrapSub,
    WrapMul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    BitNot,
}

/// Run-time services the generated code calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intrinsic {
    /// `print(s)` / `eprint(s)`: the text and a newline.
    Print,
    Eprint,
    /// `stdio.stdout()` / `stderr()`: a `Writer`.
    Stdout,
    Stderr,
    /// `writer.write(s)`: the text as is.
    WriterWrite,
    /// `writer.print(s)`: the text and a newline.
    WriterPrint,
    /// `s.len()` on a string: its byte length as `i64`.
    StrLen,
    /// `env.get(name)`: `Option<String>`.
    EnvGet,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Piece {
    Lit(String),
    Display(Expr),
    Debug(Expr),
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i128),
    Bool(bool),
    Str(String),
    Unit,
    Local(LocalId),
    Call(FnId, Vec<Expr>),
    Intrinsic(Intrinsic, Vec<Expr>),
    /// Panic with a message (`panic`, `todo`, `unimplemented`, a failed
    /// `assert`); the operand is the message, a string.
    Panic(Box<Expr>),
    /// `skip("reason")` in a test: print the reason and exit with
    /// [`SKIP_EXIT`].
    Skip(Box<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// Integer to integer; traps when the value does not fit.
    Cast(Box<Expr>),
    StructLit(Vec<Expr>),
    Field(Box<Expr>, usize),
    EnumLit(u32, Vec<Expr>),
    /// An error value: global case id and payload.
    ErrLit(u32, Vec<Expr>),
    WrapOk(Box<Expr>),
    WrapErr(Box<Expr>),
    Block(Vec<Stmt>, Option<Box<Expr>>),
    If(Box<Expr>, Box<Expr>, Option<Box<Expr>>),
    Match(Box<Expr>, Vec<Arm>),
    Loop(LoopId, Box<Expr>),
    While(LoopId, Box<Expr>, Box<Expr>),
    Break(LoopId, Option<Box<Expr>>),
    Continue(LoopId),
    Return(Option<Box<Expr>>),
    /// Unwrap an error union or return its error from the function.
    Try(Box<Expr>),
    /// Unwrap an error union or evaluate the handler, which may bind the
    /// error.
    Catch(Box<Expr>, Option<LocalId>, Box<Expr>),
    /// `x!`: unwrap an error union or panic.
    Unwrap(Box<Expr>),
    Template(Vec<Piece>),
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub enum Pat {
    Wild,
    Bind(LocalId),
    Int(i128),
    Bool(bool),
    Str(String),
    Range(i128, i128),
    /// Enum case index and payload patterns.
    Case(u32, Vec<Pat>),
    /// Struct field patterns by field index.
    Struct(Vec<(usize, Pat)>),
    Ok(Box<Pat>),
    /// Error case id and payload patterns.
    ErrCase(u32, Vec<Pat>),
    /// `error e` (or `error _`): any error.
    ErrAny(Box<Pat>),
    Or(Vec<Pat>),
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Let(Pat, Expr),
    Expr(Expr),
    /// Assign to a local or a field path inside it.
    Assign(LocalId, Vec<usize>, Expr),
    Defer(Expr),
    /// Runs on an error return of the function; the binding gets the error.
    Errdefer(Option<LocalId>, Expr, Span),
}
