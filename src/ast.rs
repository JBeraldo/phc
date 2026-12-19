#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StringPart {
    Text(String),
    Variable(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TypeConstructor {
    Class(String),
    Result,
    Map,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Application {
    pub(crate) base: TypeConstructor,
    pub(crate) args: Vec<Type>,
    pub(crate) line: usize,
    pub(crate) column: usize,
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
    Parameter(String),
    Applied(Box<Application>),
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
            Type::Parameter(_) | Type::Applied(..) => unreachable!("unspecialized type"),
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
            Type::Class(name) | Type::Parameter(name) => name.clone(),
            Type::Applied(app) => {
                let name = match &app.base {
                    TypeConstructor::Class(name) => name,
                    TypeConstructor::Result => "Result",
                    TypeConstructor::Map => "map",
                };
                format!(
                    "{name}<{}>",
                    app.args
                        .iter()
                        .map(Type::name)
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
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
pub(crate) struct InterfaceDecl {
    pub(crate) name: String,
    pub(crate) methods: Vec<Function>,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Program {
    pub(crate) interfaces: Vec<InterfaceDecl>,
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
    pub(crate) type_params: Vec<String>,
    pub(crate) implements: Vec<String>,
    pub(crate) name: String,
    pub(crate) fields: Vec<ClassField>,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub(crate) type_params: Vec<String>,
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
pub(crate) enum GenericUse {
    Call(String, Vec<Type>),
    Construct(Type),
    Case(Type, String),
    Result(bool, Vec<Type>),
}

#[derive(Clone, Debug)]
pub(crate) enum ExprKind {
    Generic(GenericUse, Vec<Expr>),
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

// Mutable traversal shared by passes that resolve expressions before checking.
pub(crate) trait VisitMut {
    fn block(&mut self, body: &mut [Stmt]) -> Result<(), String> {
        use StmtKind::*;
        for stmt in body {
            match &mut stmt.kind {
                Assign(_, e) | Expr(e) | Return(Some(e)) => self.visit(e)?,
                IndexAssign(_, i, e) => {
                    if let Some(i) = i {
                        self.visit(i)?;
                    }
                    self.visit(e)?;
                }
                PropertyAssign(o, _, e) => {
                    self.visit(o)?;
                    self.visit(e)?;
                }
                Echo(args) => self.list(args)?,
                If(c, a, b) => {
                    self.visit(c)?;
                    self.block(a)?;
                    self.block(b)?;
                }
                While(c, b) => {
                    self.visit(c)?;
                    self.block(b)?;
                }
                For(i, c, s, b) => {
                    self.block(i)?;
                    self.visit(c)?;
                    self.block(s)?;
                    self.block(b)?;
                }
                Return(None) | Break | Continue => (),
            }
        }
        Ok(())
    }
    fn list(&mut self, args: &mut [Expr]) -> Result<(), String> {
        for e in args {
            self.visit(e)?;
        }
        Ok(())
    }
    fn visit(&mut self, e: &mut Expr) -> Result<(), String>;
    fn children(&mut self, e: &mut Expr) -> Result<(), String> {
        use ExprKind::*;
        match &mut e.kind {
            Generic(_, a) | Array(a) | Call(_, a) | New(_, a) => self.list(a)?,
            Count(x) | Index(_, x) | Property(x, _) | Unary(_, x) => self.visit(x)?,
            MethodCall(x, _, args) => {
                self.visit(x)?;
                self.list(args)?;
            }
            EnumCase(..) | Constant(_) => (),
            Map(entries) => {
                for (k, v) in entries {
                    self.visit(k)?;
                    self.visit(v)?;
                }
            }
            Lookup(a, b) | Binary(a, _, b) => {
                self.visit(a)?;
                self.visit(b)?;
            }
            Match(x, arms, d) => {
                self.visit(x)?;
                for (keys, v) in arms {
                    self.list(keys)?;
                    self.visit(v)?;
                }
                self.visit(d)?;
            }
            Integer(_) | Bool(_) | String(_) | Null | Variable(_) | Append(_) | Interpolated(_) => {
            }
        }
        Ok(())
    }
}
