#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StringPart {
    Text(String),
    Variable(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Type {
    Int,
    Bool,
    String,
    Map(Box<Type>),
    Enum(String),
    Array(Box<Type>),
    Class(String),
    Interface(String, String, Vec<String>),
    Null,
    Nullable(Box<Type>),
    Void,
}

impl Type {
    pub(crate) fn qbe(&self) -> &'static str {
        match self {
            Type::Int | Type::String | Type::Map(_) | Type::Enum(_) | Type::Array(_) => "l",
            Type::Class(_) | Type::Interface(..) | Type::Null | Type::Nullable(_) => "l",
            Type::Bool => "w",
            Type::Void => "",
        }
    }

    pub(crate) fn name(&self) -> String {
        match self {
            Type::Int => "int".into(),
            Type::Bool => "bool".into(),
            Type::String => "string".into(),
            Type::Map(t) => format!("map<string,{}>", t.name()),
            Type::Enum(name) => name.clone(),
            Type::Array(t) => format!("array<{}>", t.name()),
            Type::Class(name) => name.clone(),
            Type::Interface(name, _, _) => name.clone(),
            Type::Null => "null".into(),
            Type::Nullable(t) => format!("?{}", t.name()),
            Type::Void => "void".into(),
        }
    }

    pub(crate) fn array_element(&self) -> Option<Type> {
        if let Type::Array(t) | Type::Map(t) = self {
            Some(*t.clone())
        } else {
            None
        }
    }
    pub(crate) fn array_of(element: &Type) -> Option<Type> {
        (!matches!(element, Type::Void | Type::Null))
            .then(|| Type::Array(Box::new(element.clone())))
    }
    pub(crate) fn managed(&self) -> bool {
        matches!(
            self,
            Type::Nullable(_)
                | Type::Map(_)
                | Type::Array(_)
                | Type::Class(_)
                | Type::Interface(..)
                | Type::String
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Program {
    pub(crate) enums: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) constants: Vec<(String, Expr)>,
    pub(crate) functions: Vec<Function>,
    pub(crate) classes: Vec<ClassDecl>,
    pub(crate) statements: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub(crate) struct ClassField {
    pub(crate) readonly: bool,
    pub(crate) name: String,
    pub(crate) ty: Type,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ClassDecl {
    pub(crate) name: String,
    pub(crate) fields: Vec<ClassField>,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub(crate) name: String,
    pub(crate) owner_class: Option<String>,
    pub(crate) params: Vec<(String, Type)>,
    pub(crate) return_type: Type,
    pub(crate) body: Vec<Stmt>,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Stmt {
    pub(crate) kind: StmtKind,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum StmtKind {
    Assign(String, Expr),
    IndexAssign(String, Option<Expr>, Expr),
    PropertyAssign(Box<Expr>, String, Expr),
    Echo(Vec<Expr>),
    Return(Option<Expr>),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    For(Vec<Stmt>, Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    Break,
    Continue,
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub(crate) struct Expr {
    pub(crate) callee: std::cell::OnceCell<usize>,
    pub(crate) ty: std::cell::OnceCell<Type>,
    pub(crate) kind: ExprKind,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum ExprKind {
    EnumCase(String, String),
    Map(Vec<(Expr, Expr)>),
    Lookup(Box<Expr>, Box<Expr>),
    Null,
    Constant(String),
    Match(Box<Expr>, Vec<(Vec<Expr>, Expr)>, Box<Expr>),
    Integer(i64),
    Bool(bool),
    String(String),
    Interpolated(Vec<StringPart>),
    Variable(String),
    Array(Vec<Expr>),
    Count(Box<Expr>),
    Index(String, Box<Expr>),
    Append(String),
    New(String, Vec<Expr>),
    Property(Box<Expr>, String),
    MethodCall(Box<Expr>, String, Vec<Expr>),
    Call(String, Vec<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(Box<Expr>, BinaryOp, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Negate,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Concat,
    Modulo,
    And,
    Or,
    Coalesce,
    Add,
    Subtract,
    Multiply,
    Divide,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}
