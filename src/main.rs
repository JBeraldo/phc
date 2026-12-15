use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    line: usize,
    column: usize,
}

#[derive(Clone, Debug)]
enum TokenKind {
    Ident(String),
    Variable(String),
    Integer(i64),
    String(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semicolon,
    Plus,
    Minus,
    Star,
    Slash,
    Bang,
    Equal,
    EqualEqual,
    BangEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Eof,
}

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
}

impl Lexer {
    fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn current(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.current()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn starts_with(&self, value: &str) -> bool {
        value
            .chars()
            .enumerate()
            .all(|(i, c)| self.peek(i) == Some(c))
    }

    fn skip_space_and_comments(&mut self) -> Result<(), String> {
        loop {
            if self.starts_with("<?php") {
                for _ in 0..5 {
                    self.advance();
                }
            } else if self.starts_with("?>") {
                self.advance();
                self.advance();
            } else if self.current().is_some_and(char::is_whitespace) {
                self.advance();
            } else if self.starts_with("//") || self.current() == Some('#') {
                while self.current().is_some_and(|c| c != '\n') {
                    self.advance();
                }
            } else if self.starts_with("/*") {
                let line = self.line;
                let column = self.column;
                self.advance();
                self.advance();
                while !self.starts_with("*/") {
                    if self.current().is_none() {
                        return Err(format!("{line}:{column}: unterminated block comment"));
                    }
                    self.advance();
                }
                self.advance();
                self.advance();
            } else {
                return Ok(());
            }
        }
    }

    fn next_token(&mut self) -> Result<Token, String> {
        self.skip_space_and_comments()?;
        let line = self.line;
        let column = self.column;
        let Some(ch) = self.current() else {
            return Ok(Token {
                kind: TokenKind::Eof,
                line,
                column,
            });
        };

        let kind = if ch == '$' {
            self.advance();
            let Some(first) = self.current() else {
                return Err(format!(
                    "{line}:{column}: expected a variable name after '$'"
                ));
            };
            if !is_ident_start(first) {
                return Err(format!(
                    "{line}:{column}: expected a variable name after '$'"
                ));
            }
            let mut name = String::new();
            while self.current().is_some_and(is_ident_continue) {
                name.push(self.advance().unwrap());
            }
            TokenKind::Variable(name)
        } else if ch.is_ascii_digit() {
            let mut digits = String::new();
            while self.current().is_some_and(|c| c.is_ascii_digit()) {
                digits.push(self.advance().unwrap());
            }
            let value = digits.parse::<i64>().map_err(|_| {
                format!("{line}:{column}: integer literal is outside the signed 64-bit range")
            })?;
            TokenKind::Integer(value)
        } else if is_ident_start(ch) {
            let mut name = String::new();
            while self.current().is_some_and(is_ident_continue) {
                name.push(self.advance().unwrap());
            }
            TokenKind::Ident(name)
        } else if ch == '\'' || ch == '"' {
            self.advance();
            let mut value = String::new();
            loop {
                match self.advance() {
                    None => return Err(format!("{line}:{column}: unterminated string literal")),
                    Some(c) if c == ch => break,
                    Some('\\') => match self.advance() {
                        None => return Err(format!("{line}:{column}: unterminated string escape")),
                        Some('n') => value.push('\n'),
                        Some('r') => value.push('\r'),
                        Some('t') => value.push('\t'),
                        Some('\\') => value.push('\\'),
                        Some('"') => value.push('"'),
                        Some('\'') => value.push('\''),
                        Some('$') => value.push('$'),
                        Some(other) => {
                            value.push('\\');
                            value.push(other);
                        }
                    },
                    Some(c) => value.push(c),
                }
            }
            TokenKind::String(value)
        } else {
            match ch {
                '(' => {
                    self.advance();
                    TokenKind::LParen
                }
                ')' => {
                    self.advance();
                    TokenKind::RParen
                }
                '{' => {
                    self.advance();
                    TokenKind::LBrace
                }
                '}' => {
                    self.advance();
                    TokenKind::RBrace
                }
                ',' => {
                    self.advance();
                    TokenKind::Comma
                }
                ':' => {
                    self.advance();
                    TokenKind::Colon
                }
                ';' => {
                    self.advance();
                    TokenKind::Semicolon
                }
                '+' => {
                    self.advance();
                    TokenKind::Plus
                }
                '-' => {
                    self.advance();
                    TokenKind::Minus
                }
                '*' => {
                    self.advance();
                    TokenKind::Star
                }
                '/' => {
                    self.advance();
                    TokenKind::Slash
                }
                '!' if self.peek(1) == Some('=') => {
                    self.advance();
                    self.advance();
                    TokenKind::BangEqual
                }
                '!' => {
                    self.advance();
                    TokenKind::Bang
                }
                '=' if self.peek(1) == Some('=') => {
                    self.advance();
                    self.advance();
                    TokenKind::EqualEqual
                }
                '=' => {
                    self.advance();
                    TokenKind::Equal
                }
                '<' if self.peek(1) == Some('=') => {
                    self.advance();
                    self.advance();
                    TokenKind::LessEqual
                }
                '<' => {
                    self.advance();
                    TokenKind::Less
                }
                '>' if self.peek(1) == Some('=') => {
                    self.advance();
                    self.advance();
                    TokenKind::GreaterEqual
                }
                '>' => {
                    self.advance();
                    TokenKind::Greater
                }
                _ => return Err(format!("{line}:{column}: unexpected character {ch:?}")),
            }
        };
        Ok(Token { kind, line, column })
    }

    fn tokenize(mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token()?;
            let done = matches!(token.kind, TokenKind::Eof);
            tokens.push(token);
            if done {
                return Ok(tokens);
            }
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Type {
    Int,
    Bool,
    String,
    Void,
}

impl Type {
    fn qbe(self) -> &'static str {
        match self {
            Type::Int | Type::String => "l",
            Type::Bool => "w",
            Type::Void => "",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Type::Int => "int",
            Type::Bool => "bool",
            Type::String => "string",
            Type::Void => "void",
        }
    }
}

#[derive(Clone, Debug)]
struct Program {
    functions: Vec<Function>,
    statements: Vec<Stmt>,
}

#[derive(Clone, Debug)]
struct Function {
    name: String,
    params: Vec<(String, Type)>,
    return_type: Type,
    body: Vec<Stmt>,
    line: usize,
    column: usize,
}

#[derive(Clone, Debug)]
struct Stmt {
    kind: StmtKind,
    line: usize,
    column: usize,
}

#[derive(Clone, Debug)]
enum StmtKind {
    Assign(String, Expr),
    Echo(Vec<Expr>),
    Return(Option<Expr>),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    Expr(Expr),
}

#[derive(Clone, Debug)]
struct Expr {
    kind: ExprKind,
    line: usize,
    column: usize,
}

#[derive(Clone, Debug)]
enum ExprKind {
    Integer(i64),
    Bool(bool),
    String(String),
    Variable(String),
    Call(String, Vec<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(Box<Expr>, BinaryOp, Box<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp {
    Negate,
    Not,
}

#[derive(Clone, Copy, Debug)]
enum BinaryOp {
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

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }
    fn current(&self) -> &Token {
        &self.tokens[self.pos]
    }
    fn advance(&mut self) -> Token {
        let token = self.current().clone();
        if !matches!(token.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        token
    }
    fn error(&self, message: &str) -> String {
        format!(
            "{}:{}: {message}",
            self.current().line,
            self.current().column
        )
    }
    fn is_ident(&self, wanted: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Ident(name) if name.eq_ignore_ascii_case(wanted))
    }
    fn eat_ident(&mut self, wanted: &str) -> bool {
        if self.is_ident(wanted) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn same_kind(&self, wanted: &TokenKind) -> bool {
        std::mem::discriminant(&self.current().kind) == std::mem::discriminant(wanted)
    }
    fn eat(&mut self, wanted: TokenKind) -> bool {
        if self.same_kind(&wanted) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, wanted: TokenKind, what: &str) -> Result<Token, String> {
        if self.same_kind(&wanted) {
            Ok(self.advance())
        } else {
            Err(self.error(&format!("expected {what}")))
        }
    }
    fn identifier(&mut self) -> Result<(String, Token), String> {
        match self.current().kind.clone() {
            TokenKind::Ident(name) => {
                let token = self.advance();
                Ok((name, token))
            }
            _ => Err(self.error("expected an identifier")),
        }
    }

    fn parse_program(&mut self) -> Result<Program, String> {
        let mut functions = Vec::new();
        let mut statements = Vec::new();
        while !matches!(self.current().kind, TokenKind::Eof) {
            if self.is_ident("function") {
                functions.push(self.parse_function()?);
            } else {
                statements.push(self.parse_statement()?);
            }
        }
        Ok(Program {
            functions,
            statements,
        })
    }

    fn parse_function(&mut self) -> Result<Function, String> {
        let start = self.advance();
        let (name, _) = self.identifier()?;
        self.expect(TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        if !self.same_kind(&TokenKind::RParen) {
            loop {
                let ty = self.parse_type(false)?;
                let variable =
                    self.expect(TokenKind::Variable(String::new()), "a parameter variable")?;
                let TokenKind::Variable(param_name) = variable.kind else {
                    unreachable!()
                };
                params.push((param_name, ty));
                if !self.eat(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        self.expect(TokenKind::Colon, "':' before the return type")?;
        let return_type = self.parse_type(true)?;
        let body = self.parse_block()?;
        Ok(Function {
            name,
            params,
            return_type,
            body,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_type(&mut self, allow_void: bool) -> Result<Type, String> {
        let (name, _) = self.identifier()?;
        match name.to_ascii_lowercase().as_str() {
            "int" => Ok(Type::Int),
            "bool" => Ok(Type::Bool),
            "string" => Ok(Type::String),
            "void" if allow_void => Ok(Type::Void),
            "void" => Err(self.error("parameters cannot have type void")),
            _ => Err(self.error(&format!("unsupported type '{name}'"))),
        }
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(TokenKind::LBrace, "'{' to start a block")?;
        let mut statements = Vec::new();
        while !self.same_kind(&TokenKind::RBrace) {
            if matches!(self.current().kind, TokenKind::Eof) {
                return Err(self.error("expected '}' before end of file"));
            }
            statements.push(self.parse_statement()?);
        }
        self.advance();
        Ok(statements)
    }

    fn parse_statement(&mut self) -> Result<Stmt, String> {
        let line = self.current().line;
        let column = self.current().column;
        let kind = if self.eat_ident("if") {
            self.expect(TokenKind::LParen, "'(' after if")?;
            let condition = self.parse_expression(0)?;
            self.expect(TokenKind::RParen, "')' after the if condition")?;
            let then_body = self.parse_block()?;
            let else_body = if self.eat_ident("else") {
                self.parse_block()?
            } else {
                Vec::new()
            };
            StmtKind::If(condition, then_body, else_body)
        } else if self.eat_ident("return") {
            let value = if self.same_kind(&TokenKind::Semicolon) {
                None
            } else {
                Some(self.parse_expression(0)?)
            };
            self.expect(TokenKind::Semicolon, "';' after return")?;
            StmtKind::Return(value)
        } else if self.eat_ident("echo") {
            let mut values = vec![self.parse_expression(0)?];
            while self.eat(TokenKind::Comma) {
                values.push(self.parse_expression(0)?);
            }
            self.expect(TokenKind::Semicolon, "';' after echo")?;
            StmtKind::Echo(values)
        } else if let TokenKind::Variable(name) = self.current().kind.clone() {
            self.advance();
            self.expect(TokenKind::Equal, "'=' in assignment")?;
            let value = self.parse_expression(0)?;
            self.expect(TokenKind::Semicolon, "';' after assignment")?;
            StmtKind::Assign(name, value)
        } else {
            let value = self.parse_expression(0)?;
            self.expect(TokenKind::Semicolon, "';' after expression")?;
            StmtKind::Expr(value)
        };
        Ok(Stmt { kind, line, column })
    }

    fn parse_expression(&mut self, min_precedence: u8) -> Result<Expr, String> {
        let mut left = self.parse_prefix()?;
        loop {
            let Some((operator, precedence)) = self.current_binary_op() else {
                break;
            };
            if precedence < min_precedence {
                break;
            }
            self.advance();
            let right = self.parse_expression(precedence + 1)?;
            let line = left.line;
            let column = left.column;
            left = Expr {
                kind: ExprKind::Binary(Box::new(left), operator, Box::new(right)),
                line,
                column,
            };
        }
        Ok(left)
    }

    fn current_binary_op(&self) -> Option<(BinaryOp, u8)> {
        Some(match self.current().kind {
            TokenKind::EqualEqual => (BinaryOp::Equal, 1),
            TokenKind::BangEqual => (BinaryOp::NotEqual, 1),
            TokenKind::Less => (BinaryOp::Less, 2),
            TokenKind::LessEqual => (BinaryOp::LessEqual, 2),
            TokenKind::Greater => (BinaryOp::Greater, 2),
            TokenKind::GreaterEqual => (BinaryOp::GreaterEqual, 2),
            TokenKind::Plus => (BinaryOp::Add, 3),
            TokenKind::Minus => (BinaryOp::Subtract, 3),
            TokenKind::Star => (BinaryOp::Multiply, 4),
            TokenKind::Slash => (BinaryOp::Divide, 4),
            _ => return None,
        })
    }

    fn parse_prefix(&mut self) -> Result<Expr, String> {
        let token = self.advance();
        let line = token.line;
        let column = token.column;
        let kind = match token.kind {
            TokenKind::Integer(value) => ExprKind::Integer(value),
            TokenKind::String(value) => ExprKind::String(value),
            TokenKind::Variable(name) => ExprKind::Variable(name),
            TokenKind::Bang => ExprKind::Unary(UnaryOp::Not, Box::new(self.parse_expression(5)?)),
            TokenKind::Minus => {
                ExprKind::Unary(UnaryOp::Negate, Box::new(self.parse_expression(5)?))
            }
            TokenKind::LParen => {
                let expr = self.parse_expression(0)?;
                self.expect(TokenKind::RParen, "')' after expression")?;
                return Ok(expr);
            }
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("true") => ExprKind::Bool(true),
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("false") => ExprKind::Bool(false),
            TokenKind::Ident(name) => {
                self.expect(TokenKind::LParen, "'(' after a function name")?;
                let mut args = Vec::new();
                if !self.same_kind(&TokenKind::RParen) {
                    loop {
                        args.push(self.parse_expression(0)?);
                        if !self.eat(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(TokenKind::RParen, "')' after function arguments")?;
                ExprKind::Call(name, args)
            }
            other => {
                return Err(format!(
                    "{line}:{column}: expected an expression, got {other:?}"
                ));
            }
        };
        Ok(Expr { kind, line, column })
    }
}

#[derive(Clone)]
struct FunctionSig {
    params: Vec<Type>,
    return_type: Type,
    label: String,
}

struct CheckedProgram {
    signatures: HashMap<String, FunctionSig>,
    function_locals: Vec<BTreeMap<String, Type>>,
    main_locals: BTreeMap<String, Type>,
}

fn canonical(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn type_error(line: usize, column: usize, message: impl AsRef<str>) -> String {
    format!("{line}:{column}: {}", message.as_ref())
}

fn check_program(program: &Program) -> Result<CheckedProgram, String> {
    let mut signatures = HashMap::new();
    for (index, function) in program.functions.iter().enumerate() {
        let key = canonical(&function.name);
        if signatures.contains_key(&key) {
            return Err(type_error(
                function.line,
                function.column,
                format!("function '{}' is already declared", function.name),
            ));
        }
        let mut names = BTreeSet::new();
        for (name, _) in &function.params {
            if !names.insert(name.clone()) {
                return Err(type_error(
                    function.line,
                    function.column,
                    format!("parameter '${name}' appears more than once"),
                ));
            }
        }
        signatures.insert(
            key,
            FunctionSig {
                params: function.params.iter().map(|(_, ty)| *ty).collect(),
                return_type: function.return_type,
                label: format!("$phc_fn_{index}"),
            },
        );
    }

    let mut function_locals = Vec::with_capacity(program.functions.len());
    for function in &program.functions {
        let mut locals = BTreeMap::new();
        for (name, ty) in &function.params {
            locals.insert(name.clone(), *ty);
        }
        let mut available = locals.clone();
        check_statements(
            &function.body,
            &mut available,
            &mut locals,
            function.return_type,
            false,
            &signatures,
        )?;
        if function.return_type != Type::Void && !always_returns(&function.body) {
            return Err(type_error(
                function.line,
                function.column,
                format!(
                    "function '{}' may finish without returning {}",
                    function.name,
                    function.return_type.name()
                ),
            ));
        }
        function_locals.push(locals);
    }

    let mut main_locals = BTreeMap::new();
    let mut available = BTreeMap::new();
    check_statements(
        &program.statements,
        &mut available,
        &mut main_locals,
        Type::Void,
        true,
        &signatures,
    )?;
    Ok(CheckedProgram {
        signatures,
        function_locals,
        main_locals,
    })
}

fn always_returns(statements: &[Stmt]) -> bool {
    for statement in statements {
        match &statement.kind {
            StmtKind::Return(_) => return true,
            StmtKind::If(_, yes, no)
                if !no.is_empty() && always_returns(yes) && always_returns(no) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn check_statements(
    statements: &[Stmt],
    available: &mut BTreeMap<String, Type>,
    all_locals: &mut BTreeMap<String, Type>,
    return_type: Type,
    in_main: bool,
    signatures: &HashMap<String, FunctionSig>,
) -> Result<(), String> {
    for statement in statements {
        match &statement.kind {
            StmtKind::Assign(name, expression) => {
                let ty = type_expression(expression, available, signatures)?;
                if ty == Type::Void {
                    return Err(type_error(
                        statement.line,
                        statement.column,
                        "cannot assign the result of a void function",
                    ));
                }
                if let Some(previous) = all_locals.get(name) {
                    if *previous != ty {
                        return Err(type_error(
                            statement.line,
                            statement.column,
                            format!(
                                "cannot assign {} to '${name}', whose type is {}",
                                ty.name(),
                                previous.name()
                            ),
                        ));
                    }
                } else {
                    all_locals.insert(name.clone(), ty);
                }
                available.insert(name.clone(), ty);
            }
            StmtKind::Echo(expressions) => {
                for expression in expressions {
                    let ty = type_expression(expression, available, signatures)?;
                    if ty == Type::Void {
                        return Err(type_error(
                            expression.line,
                            expression.column,
                            "echo cannot print a void value",
                        ));
                    }
                }
            }
            StmtKind::Return(value) => {
                if in_main {
                    return Err(type_error(
                        statement.line,
                        statement.column,
                        "return is only supported inside functions",
                    ));
                }
                match (return_type, value) {
                    (Type::Void, None) => {}
                    (Type::Void, Some(_)) => {
                        return Err(type_error(
                            statement.line,
                            statement.column,
                            "void functions cannot return a value",
                        ));
                    }
                    (_, None) => {
                        return Err(type_error(
                            statement.line,
                            statement.column,
                            format!("expected a {} return value", return_type.name()),
                        ));
                    }
                    (wanted, Some(expression)) => {
                        let got = type_expression(expression, available, signatures)?;
                        if got != wanted {
                            return Err(type_error(
                                expression.line,
                                expression.column,
                                format!(
                                    "return type is {}, expected {}",
                                    got.name(),
                                    wanted.name()
                                ),
                            ));
                        }
                    }
                }
            }
            StmtKind::If(condition, then_body, else_body) => {
                let got = type_expression(condition, available, signatures)?;
                if got != Type::Bool {
                    return Err(type_error(
                        condition.line,
                        condition.column,
                        format!("if condition has type {}, expected bool", got.name()),
                    ));
                }
                let mut then_available = available.clone();
                let mut else_available = available.clone();
                check_statements(
                    then_body,
                    &mut then_available,
                    all_locals,
                    return_type,
                    in_main,
                    signatures,
                )?;
                check_statements(
                    else_body,
                    &mut else_available,
                    all_locals,
                    return_type,
                    in_main,
                    signatures,
                )?;
                available.retain(|name, ty| {
                    then_available.get(name) == Some(ty) && else_available.get(name) == Some(ty)
                });
                for (name, ty) in then_available {
                    if else_available.get(&name) == Some(&ty) {
                        available.insert(name, ty);
                    }
                }
            }
            StmtKind::Expr(expression) => {
                type_expression(expression, available, signatures)?;
            }
        }
    }
    Ok(())
}

fn type_expression(
    expression: &Expr,
    available: &BTreeMap<String, Type>,
    signatures: &HashMap<String, FunctionSig>,
) -> Result<Type, String> {
    let fail = |message: String| Err(type_error(expression.line, expression.column, message));
    match &expression.kind {
        ExprKind::Integer(_) => Ok(Type::Int),
        ExprKind::Bool(_) => Ok(Type::Bool),
        ExprKind::String(value) => {
            if value.contains('\0') {
                fail("string literals cannot contain NUL bytes".into())
            } else {
                Ok(Type::String)
            }
        }
        ExprKind::Variable(name) => available.get(name).copied().ok_or_else(|| {
            type_error(
                expression.line,
                expression.column,
                format!("variable '${name}' is used before assignment"),
            )
        }),
        ExprKind::Call(name, args) => {
            let Some(signature) = signatures.get(&canonical(name)) else {
                return fail(format!("unknown function '{name}'"));
            };
            if args.len() != signature.params.len() {
                return fail(format!(
                    "function '{name}' expects {} argument(s), got {}",
                    signature.params.len(),
                    args.len()
                ));
            }
            for (index, (argument, wanted)) in args.iter().zip(&signature.params).enumerate() {
                let got = type_expression(argument, available, signatures)?;
                if got != *wanted {
                    return Err(type_error(
                        argument.line,
                        argument.column,
                        format!(
                            "argument {} to '{name}' has type {}, expected {}",
                            index + 1,
                            got.name(),
                            wanted.name()
                        ),
                    ));
                }
            }
            Ok(signature.return_type)
        }
        ExprKind::Unary(operator, operand) => {
            let got = type_expression(operand, available, signatures)?;
            match (operator, got) {
                (UnaryOp::Negate, Type::Int) => Ok(Type::Int),
                (UnaryOp::Not, Type::Bool) => Ok(Type::Bool),
                (UnaryOp::Negate, _) => fail(format!("unary '-' requires int, got {}", got.name())),
                (UnaryOp::Not, _) => fail(format!("'!' requires bool, got {}", got.name())),
            }
        }
        ExprKind::Binary(left, operator, right) => {
            let left_type = type_expression(left, available, signatures)?;
            let right_type = type_expression(right, available, signatures)?;
            match operator {
                BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                    if left_type == Type::Int && right_type == Type::Int {
                        Ok(Type::Int)
                    } else {
                        fail(format!(
                            "arithmetic requires two ints, got {} and {}",
                            left_type.name(),
                            right_type.name()
                        ))
                    }
                }
                _ => {
                    if left_type == Type::Int && right_type == Type::Int {
                        Ok(Type::Bool)
                    } else {
                        fail(format!(
                            "comparison requires two ints, got {} and {}",
                            left_type.name(),
                            right_type.name()
                        ))
                    }
                }
            }
        }
    }
}

struct CodeGenerator<'a> {
    program: &'a Program,
    checked: &'a CheckedProgram,
    string_ids: BTreeMap<String, usize>,
    output: String,
    temp: usize,
    label: usize,
    slots: HashMap<String, String>,
    locals: &'a BTreeMap<String, Type>,
}

fn generate_qbe(program: &Program, checked: &CheckedProgram) -> Result<String, String> {
    let mut strings = BTreeSet::new();
    for function in &program.functions {
        collect_strings(&function.body, &mut strings);
    }
    collect_strings(&program.statements, &mut strings);
    let string_ids = strings
        .into_iter()
        .enumerate()
        .map(|(id, value)| (value, id))
        .collect();
    let mut generator = CodeGenerator {
        program,
        checked,
        string_ids,
        output: String::new(),
        temp: 0,
        label: 0,
        slots: HashMap::new(),
        locals: &checked.main_locals,
    };
    generator.emit_data();
    for (index, function) in program.functions.iter().enumerate() {
        generator.emit_function(index, function)?;
    }
    generator.emit_main()?;
    Ok(generator.output)
}

fn collect_strings(statements: &[Stmt], result: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StmtKind::Assign(_, value) | StmtKind::Expr(value) => {
                collect_expr_strings(value, result)
            }
            StmtKind::Echo(values) => {
                for value in values {
                    collect_expr_strings(value, result);
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    collect_expr_strings(value, result);
                }
            }
            StmtKind::If(condition, yes, no) => {
                collect_expr_strings(condition, result);
                collect_strings(yes, result);
                collect_strings(no, result);
            }
        }
    }
}

fn collect_expr_strings(expression: &Expr, result: &mut BTreeSet<String>) {
    match &expression.kind {
        ExprKind::String(value) => {
            result.insert(value.clone());
        }
        ExprKind::Call(_, args) => {
            for arg in args {
                collect_expr_strings(arg, result);
            }
        }
        ExprKind::Unary(_, value) => collect_expr_strings(value, result),
        ExprKind::Binary(left, _, right) => {
            collect_expr_strings(left, result);
            collect_expr_strings(right, result);
        }
        _ => {}
    }
}

impl<'a> CodeGenerator<'a> {
    fn emit_data(&mut self) {
        for (value, id) in &self.string_ids {
            let _ = write!(self.output, "data $phc_str_{id} = {{");
            for byte in value.as_bytes() {
                let _ = write!(self.output, " b {byte},");
            }
            self.output.push_str(" b 0 }\n");
        }
        self.output.push('\n');
    }

    fn allocate_slots(&mut self, locals: &BTreeMap<String, Type>) {
        self.slots.clear();
        for (index, name) in locals.keys().enumerate() {
            self.slots.insert(name.clone(), format!("%slot{index}"));
        }
    }

    fn emit_function(&mut self, index: usize, function: &Function) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.function_locals[index];
        self.allocate_slots(self.locals);
        let label = &self.checked.signatures[&canonical(&function.name)].label;
        let args = function
            .params
            .iter()
            .enumerate()
            .map(|(i, (_, ty))| format!("{} %arg{i}", ty.qbe()))
            .collect::<Vec<_>>()
            .join(", ");
        let return_type = if function.return_type == Type::Void {
            String::new()
        } else {
            format!("{} ", function.return_type.qbe())
        };
        let _ = writeln!(
            self.output,
            "export function {return_type}{label}({args}) {{"
        );
        self.output.push_str("@start\n");
        for slot in self.slots.values() {
            let _ = writeln!(self.output, "    {slot} =l alloc8 8");
        }
        for (index, (name, ty)) in function.params.iter().enumerate() {
            let slot = &self.slots[name];
            let _ = writeln!(self.output, "    store{} %arg{index}, {slot}", ty.qbe());
        }
        let terminated = self.emit_statements(&function.body, function.return_type)?;
        if !terminated {
            self.output.push_str("    ret\n");
        }
        self.output.push_str("}\n\n");
        Ok(())
    }

    fn emit_main(&mut self) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.main_locals;
        self.allocate_slots(self.locals);
        self.output
            .push_str("export function w $main() {\n@start\n");
        for slot in self.slots.values() {
            let _ = writeln!(self.output, "    {slot} =l alloc8 8");
        }
        let terminated = self.emit_statements(&self.program.statements, Type::Void)?;
        if !terminated {
            self.output.push_str("    ret 0\n");
        }
        self.output.push_str("}\n");
        Ok(())
    }

    fn fresh_temp(&mut self) -> String {
        let value = format!("%t{}", self.temp);
        self.temp += 1;
        value
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        let value = format!("@{prefix}{}", self.label);
        self.label += 1;
        value
    }

    fn emit_statements(&mut self, statements: &[Stmt], return_type: Type) -> Result<bool, String> {
        for statement in statements {
            let terminated = match &statement.kind {
                StmtKind::Assign(name, expression) => {
                    let (value, ty) = self.emit_expression(expression)?;
                    let slot = self
                        .slots
                        .get(name)
                        .ok_or_else(|| format!("internal error: missing slot for '${name}'"))?
                        .clone();
                    let _ = writeln!(self.output, "    store{} {value}, {slot}", ty.qbe());
                    false
                }
                StmtKind::Echo(expressions) => {
                    for expression in expressions {
                        let (value, ty) = self.emit_expression(expression)?;
                        self.emit_echo(&value, ty);
                    }
                    false
                }
                StmtKind::Return(value) => {
                    if let Some(expression) = value {
                        let (value, _) = self.emit_expression(expression)?;
                        let _ = writeln!(self.output, "    ret {value}");
                    } else if return_type == Type::Void {
                        self.output.push_str("    ret\n");
                    } else {
                        return Err("internal error: valueless return in non-void function".into());
                    }
                    true
                }
                StmtKind::Expr(expression) => {
                    self.emit_expression(expression)?;
                    false
                }
                StmtKind::If(condition, then_body, else_body) => {
                    self.emit_if(condition, then_body, else_body, return_type)?
                }
            };
            if terminated {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn emit_if(
        &mut self,
        condition: &Expr,
        yes: &[Stmt],
        no: &[Stmt],
        return_type: Type,
    ) -> Result<bool, String> {
        let (condition, _) = self.emit_expression(condition)?;
        let yes_label = self.fresh_label("if_yes");
        let join_label = self.fresh_label("if_end");
        let no_label = if no.is_empty() {
            join_label.clone()
        } else {
            self.fresh_label("if_no")
        };
        let _ = writeln!(self.output, "    jnz {condition}, {yes_label}, {no_label}");
        let _ = writeln!(self.output, "{yes_label}");
        let yes_terminated = self.emit_statements(yes, return_type)?;
        if !yes_terminated {
            let _ = writeln!(self.output, "    jmp {join_label}");
        }
        if !no.is_empty() {
            let _ = writeln!(self.output, "{no_label}");
            let no_terminated = self.emit_statements(no, return_type)?;
            if !no_terminated {
                let _ = writeln!(self.output, "    jmp {join_label}");
            }
            if yes_terminated && no_terminated {
                return Ok(true);
            }
        } else {
            let _ = writeln!(self.output, "{join_label}");
            return Ok(false);
        }
        let _ = writeln!(self.output, "{join_label}");
        Ok(false)
    }

    fn emit_echo(&mut self, value: &str, ty: Type) {
        match ty {
            Type::Int => {
                let _ = writeln!(self.output, "    call $phc_echo_int(l {value})");
            }
            Type::String => {
                let _ = writeln!(self.output, "    call $phc_echo_string(l {value})");
            }
            Type::Bool => {
                let _ = writeln!(self.output, "    call $phc_echo_bool(w {value})");
            }
            Type::Void => {}
        }
    }

    fn emit_expression(&mut self, expression: &Expr) -> Result<(String, Type), String> {
        match &expression.kind {
            ExprKind::Integer(value) => Ok((value.to_string(), Type::Int)),
            ExprKind::Bool(value) => Ok((if *value { "1" } else { "0" }.into(), Type::Bool)),
            ExprKind::String(value) => {
                Ok((format!("$phc_str_{}", self.string_ids[value]), Type::String))
            }
            ExprKind::Variable(name) => {
                let ty = *self
                    .locals
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing type for '${name}'"))?;
                let slot = self
                    .slots
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing slot for '${name}'"))?
                    .clone();
                let temp = self.fresh_temp();
                let _ = writeln!(
                    self.output,
                    "    {temp} ={} load{} {slot}",
                    ty.qbe(),
                    ty.qbe()
                );
                Ok((temp, ty))
            }
            ExprKind::Call(name, args) => {
                let signature = self
                    .checked
                    .signatures
                    .get(&canonical(name))
                    .ok_or_else(|| format!("internal error: missing function '{name}'"))?
                    .clone();
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let (value, ty) = self.emit_expression(arg)?;
                    values.push(format!("{} {value}", ty.qbe()));
                }
                let call = format!("call {}({})", signature.label, values.join(", "));
                if signature.return_type == Type::Void {
                    let _ = writeln!(self.output, "    {call}");
                    Ok((String::new(), Type::Void))
                } else {
                    let temp = self.fresh_temp();
                    let _ = writeln!(
                        self.output,
                        "    {temp} ={} {call}",
                        signature.return_type.qbe()
                    );
                    Ok((temp, signature.return_type))
                }
            }
            ExprKind::Unary(operator, operand) => {
                let (value, _) = self.emit_expression(operand)?;
                let temp = self.fresh_temp();
                match operator {
                    UnaryOp::Negate => {
                        let _ = writeln!(self.output, "    {temp} =l sub 0, {value}");
                        Ok((temp, Type::Int))
                    }
                    UnaryOp::Not => {
                        let _ = writeln!(self.output, "    {temp} =w ceqw {value}, 0");
                        Ok((temp, Type::Bool))
                    }
                }
            }
            ExprKind::Binary(left, operator, right) => {
                let (left, _) = self.emit_expression(left)?;
                let (right, _) = self.emit_expression(right)?;
                let temp = self.fresh_temp();
                match operator {
                    BinaryOp::Add => {
                        let _ = writeln!(self.output, "    {temp} =l add {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Subtract => {
                        let _ = writeln!(self.output, "    {temp} =l sub {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Multiply => {
                        let _ = writeln!(self.output, "    {temp} =l mul {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Divide => {
                        let _ = writeln!(self.output, "    {temp} =l div {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Equal => {
                        let _ = writeln!(self.output, "    {temp} =w ceql {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::NotEqual => {
                        let _ = writeln!(self.output, "    {temp} =w cnel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::Less => {
                        let _ = writeln!(self.output, "    {temp} =w csltl {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::LessEqual => {
                        let _ = writeln!(self.output, "    {temp} =w cslel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::Greater => {
                        let _ = writeln!(self.output, "    {temp} =w csgtl {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::GreaterEqual => {
                        let _ = writeln!(self.output, "    {temp} =w csgel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                }
            }
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path = env::temp_dir().join(format!("phc-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)
            .map_err(|error| format!("could not create temporary directory: {error}"))?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn compile_to_binary(output_path: &Path, qbe_path: &str, il: &str) -> Result<(), String> {
    let temp = TempDir::new()?;
    let il_path = temp.0.join("module.ssa");
    let asm_path = temp.0.join("module.s");
    let runtime_path = temp.0.join("runtime.c");
    fs::write(&il_path, il)
        .map_err(|error| format!("could not write temporary QBE input: {error}"))?;
    fs::write(&runtime_path, RUNTIME_C)
        .map_err(|error| format!("could not write temporary runtime: {error}"))?;

    let qbe = Command::new(qbe_path)
        .arg("-o")
        .arg(&asm_path)
        .arg(&il_path)
        .output()
        .map_err(|error| format!("could not run QBE ('{qbe_path}'): {error}"))?;
    if !qbe.status.success() {
        return Err(format!(
            "QBE failed:\n{}",
            String::from_utf8_lossy(&qbe.stderr)
        ));
    }

    let cc = Command::new("cc")
        .arg("-o")
        .arg(output_path)
        .arg(&asm_path)
        .arg(&runtime_path)
        .output()
        .map_err(|error| format!("could not run the C compiler 'cc': {error}"))?;
    if !cc.status.success() {
        return Err(format!(
            "C compiler failed:\n{}",
            String::from_utf8_lossy(&cc.stderr)
        ));
    }
    Ok(())
}

const RUNTIME_C: &str = r#"
#include <stdint.h>
#include <stdio.h>

void phc_echo_int(int64_t value) {
    printf("%lld", (long long)value);
}

void phc_echo_bool(int32_t value) {
    if (value) fputs("1", stdout);
}

void phc_echo_string(const char *value) {
    fputs(value, stdout);
}
"#;

fn compile_source(source: &str) -> Result<String, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let program = Parser::new(tokens).parse_program()?;
    let checked = check_program(&program)?;
    generate_qbe(&program, &checked)
}

fn usage() {
    println!("Usage:\n  phc <source.php> [-o output]\n  phc --emit-qbe <source.php>\n  phc --help");
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        usage();
        return Ok(());
    }
    let emit_qbe = args[0] == "--emit-qbe";
    let source_arg = if emit_qbe { args.get(1) } else { args.first() }
        .ok_or_else(|| "missing PHP source file".to_string())?;
    let source_path = PathBuf::from(source_arg);
    let source = fs::read_to_string(&source_path)
        .map_err(|error| format!("could not read '{}': {error}", source_path.display()))?;
    let il =
        compile_source(&source).map_err(|error| format!("{}: {error}", source_path.display()))?;
    if emit_qbe {
        print!("{il}");
        return Ok(());
    }

    let mut output_path = PathBuf::from("a.out");
    let mut index = 1;
    while index < args.len() {
        if args[index] == "-o" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "expected a path after -o".to_string())?;
            output_path = PathBuf::from(value);
        } else {
            return Err(format!("unknown argument '{}'", args[index]));
        }
        index += 1;
    }
    let qbe_path = env::var("PHC_QBE").unwrap_or_else(|_| "qbe".into());
    compile_to_binary(&output_path, &qbe_path, &il)?;
    println!("built {}", output_path.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("phc: {error}");
        std::process::exit(1);
    }
}
