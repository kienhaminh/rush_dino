//! Abstract syntax tree for JSX + lightweight JS expressions.

#[derive(Debug, Clone)]
pub(crate) struct ProgramAst {
    pub stmts: Vec<Stmt>,
    pub root: Option<Expr>,
}

#[derive(Debug, Clone)]
pub(crate) enum Stmt {
    /// `const x = expr;` or `let x = expr;`
    Let { name: String, value: Expr },
    /// `const [val, setVal] = useState(init);` or `const [a, b] = expr;`
    LetArray { names: Vec<String>, value: Expr },
    /// `const { a, b } = expr;`
    LetObject { names: Vec<String>, value: Expr },
    /// `function name(p1, p2) { ... }`
    FnDecl {
        name: String,
        params: Vec<String>,
        body: Expr,
    },
    /// `return expr;`
    Return(Expr),
    /// Standalone expression statement (e.g., `setCount(count + 1)` or root JSX).
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub(crate) enum Expr {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Template(Vec<TemplatePart>),
    Ident(String),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Member {
        object: Box<Expr>,
        property: String,
        optional: bool,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Arrow {
        params: Vec<String>,
        body: Box<Expr>,
    },
    Block(Vec<Stmt>),
    Jsx(JsxElement),
    Fragment(Vec<JsxChild>),
}

#[derive(Debug, Clone)]
pub(crate) enum TemplatePart {
    Literal(String),
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Nullish,
}

#[derive(Debug, Clone)]
pub(crate) struct JsxElement {
    pub tag: String,
    pub attrs: Vec<JsxAttr>,
    pub children: Vec<JsxChild>,
}

#[derive(Debug, Clone)]
pub(crate) struct JsxAttr {
    pub name: String,
    pub value: Expr,
}

#[derive(Debug, Clone)]
pub(crate) enum JsxChild {
    Text(String),
    Expr(Expr),
    Element(JsxElement),
    Fragment(Vec<JsxChild>),
}
