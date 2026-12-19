use crate::{
    ast::*,
    lexer::{Token, TokenKind},
};
use std::collections::{BTreeMap, HashMap};

pub(crate) struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    namespace: String,
    type_params: Vec<String>,
    class_imports: HashMap<String, String>,
    function_imports: HashMap<String, String>,
    constant_imports: HashMap<String, String>,
}

impl Parser {
    pub(crate) fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            namespace: String::new(),
            type_params: Vec::new(),
            class_imports: HashMap::new(),
            function_imports: HashMap::new(),
            constant_imports: HashMap::new(),
        }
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

    pub(crate) fn parse_program(&mut self) -> Result<Program, String> {
        let mut functions = Vec::new();
        let mut classes = Vec::new();
        let mut interfaces = Vec::new();
        let mut statements = Vec::new();
        let mut constants = Vec::new();
        let mut enums = BTreeMap::new();
        while !matches!(self.current().kind, TokenKind::Eof) {
            if self.eat(TokenKind::Semicolon) {
                continue;
            } else if self.eat_ident("namespace") {
                self.parse_namespace()?;
            } else if self.eat_ident("use") {
                self.parse_use()?;
            } else if self.eat_ident("const") {
                let (name, _) = self.identifier()?;
                self.expect(TokenKind::Equal, "'=' after constant name")?;
                let value = self.parse_expression(0)?;
                self.expect(TokenKind::Semicolon, "';' after constant declaration")?;
                constants.push((self.qualify_name(&name, false), value));
            } else if self.is_ident("interface") {
                interfaces.push(self.parse_interface()?);
            } else if self.is_ident("class") {
                classes.push(self.parse_class(&mut functions)?);
            } else if self.is_ident("enum") {
                let (name, cases) = self.parse_enum()?;
                if enums.insert(name, cases).is_some() {
                    return Err(self.error("duplicate enum declaration"));
                }
            } else if self.is_ident("function") {
                functions.push(self.parse_function()?);
            } else {
                self.parse_into(&mut statements)?;
            }
        }
        Ok(Program {
            interfaces,
            functions,
            classes,
            statements,
            constants,
            enums,
        })
    }

    fn parse_function(&mut self) -> Result<Function, String> {
        self.parse_function_for(None, &mut Vec::new(), false)
    }

    fn parse_function_for(
        &mut self,
        owner_class: Option<String>,
        fields: &mut Vec<ClassField>,
        signature_only: bool,
    ) -> Result<Function, String> {
        let start = self.advance();
        let (name, _) = self.identifier()?;
        if owner_class.is_none() && name.eq_ignore_ascii_case("count") {
            return Err(self.error("count is reserved for arrays"));
        }
        if owner_class.is_some() && self.same_kind(&TokenKind::Less) {
            return Err(self.error("generic methods are not supported"));
        }
        if owner_class.is_none() {
            self.type_params = self.parse_type_params()?;
            if !self.type_params.is_empty()
                && (name.eq_ignore_ascii_case("ok") || name.eq_ignore_ascii_case("err"))
            {
                return Err(self.error("generic functions ok and err are reserved for Result"));
            }
        }
        let name = if owner_class.is_none() {
            self.qualify_name(&name, false)
        } else {
            name
        };
        self.expect(TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        if !self.same_kind(&TokenKind::RParen) {
            loop {
                let promote = owner_class.is_some()
                    && name.eq_ignore_ascii_case("__construct")
                    && self.eat_ident("public");
                if promote && !self.eat_ident("readonly") {
                    return Err(self.error("promoted parameters require public readonly"));
                }
                let ty = self.parse_type(false)?;
                let variable =
                    self.expect(TokenKind::Variable(String::new()), "a parameter variable")?;
                let TokenKind::Variable(param_name) = variable.kind else {
                    unreachable!()
                };
                if promote {
                    fields.push(ClassField {
                        readonly: true,
                        name: param_name.clone(),
                        ty: ty.clone(),
                        line: variable.line,
                        column: variable.column,
                    });
                }
                params.push((param_name, ty));
                if !self.eat(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        let return_type = if owner_class.is_some() && name.eq_ignore_ascii_case("__construct") {
            Type::Void
        } else {
            self.expect(TokenKind::Colon, "':' before the return type")?;
            self.parse_type(true)?
        };
        let body = if signature_only {
            self.expect(TokenKind::Semicolon, "';' after interface method")?;
            Vec::new()
        } else {
            self.parse_block()?
        };
        let type_params = if owner_class.is_none() {
            std::mem::take(&mut self.type_params)
        } else {
            Vec::new()
        };
        Ok(Function {
            type_params,
            name,
            owner_class,
            params,
            return_type,
            body,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_interface(&mut self) -> Result<InterfaceDecl, String> {
        let start = self.advance();
        let (local, _) = self.identifier()?;
        let name = self.qualify_name(&local, false).to_ascii_lowercase();
        self.expect(TokenKind::LBrace, "'{' after interface name")?;
        let mut methods = Vec::new();
        while !self.eat(TokenKind::RBrace) {
            if !self.eat_ident("public") || !self.is_ident("function") {
                return Err(self.error("expected a public interface method"));
            }
            let method = self.parse_function_for(Some(name.clone()), &mut Vec::new(), true)?;
            if method.name.eq_ignore_ascii_case("__construct") {
                return Err(self.error("interface constructors are not supported"));
            }
            methods.push(method);
        }
        Ok(InterfaceDecl {
            name,
            methods,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_type_params(&mut self) -> Result<Vec<String>, String> {
        let mut params: Vec<String> = Vec::new();
        if !self.eat(TokenKind::Less) {
            return Ok(params);
        }
        loop {
            let (name, token) = self.identifier()?;
            if params.iter().any(|p| p.eq_ignore_ascii_case(&name)) {
                return Err(format!(
                    "{}:{}: duplicate generic parameter '{name}'",
                    token.line, token.column
                ));
            }
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "int" | "bool" | "string" | "void" | "array" | "map" | "null" | "result"
            ) {
                return Err(self.error("reserved type parameter name"));
            }
            params.push(name);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::Greater, "'>' after type parameters")?;
        Ok(params)
    }

    fn parse_type_args(&mut self) -> Result<Vec<Type>, String> {
        self.expect(TokenKind::Less, "'<' before type arguments")?;
        let mut args = vec![self.parse_type(false)?];
        while self.eat(TokenKind::Comma) {
            args.push(self.parse_type(false)?);
        }
        self.expect(TokenKind::Greater, "'>' after type arguments")?;
        Ok(args)
    }

    fn named_type(&mut self, name: &str, absolute: bool) -> Result<Type, String> {
        if !absolute && self.type_params.iter().any(|p| p == name) {
            return Ok(Type::Parameter(name.into()));
        }
        let resolved = self
            .resolve_name(name, absolute, &self.class_imports)
            .to_ascii_lowercase();
        if self.same_kind(&TokenKind::Less) {
            let base = if name.eq_ignore_ascii_case("result") {
                TypeConstructor::Result
            } else {
                TypeConstructor::Class(resolved)
            };
            let token = self.current().clone();
            let args = self.parse_type_args()?;
            Ok(Type::Applied(Box::new(Application {
                base,
                args,
                line: token.line,
                column: token.column,
            })))
        } else {
            Ok(Type::Class(resolved))
        }
    }

    fn parse_class(&mut self, functions: &mut Vec<Function>) -> Result<ClassDecl, String> {
        let start = self.advance();
        let (local_name, _) = self.identifier()?;
        let name = self.qualify_name(&local_name, false).to_ascii_lowercase();
        self.type_params = self.parse_type_params()?;
        if local_name.eq_ignore_ascii_case("result") && !self.type_params.is_empty() {
            return Err(self.error("the generic type name Result is reserved"));
        }
        let mut implements = Vec::new();
        if self.eat_ident("implements") {
            loop {
                let absolute = self.eat(TokenKind::Backslash);
                let (first, _) = self.identifier()?;
                let (interface, _) = self.parse_qualified_tail(first)?;
                implements.push(
                    self.resolve_name(&interface, absolute, &self.class_imports)
                        .to_ascii_lowercase(),
                );
                if !self.eat(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::LBrace, "'{' after class name")?;
        let mut fields = Vec::new();
        while !self.same_kind(&TokenKind::RBrace) {
            if matches!(self.current().kind, TokenKind::Eof) {
                return Err(self.error("expected '}' before end of class"));
            }
            if self.eat_ident("public") {
                // Public is the only supported visibility modifier.
            }
            if self.is_ident("function") {
                let method = self.parse_function_for(Some(name.clone()), &mut fields, false)?;
                functions.push(method);
            } else {
                let line = self.current().line;
                let column = self.current().column;
                let ty = self.parse_type(false)?;
                let variable =
                    self.expect(TokenKind::Variable(String::new()), "a property name")?;
                let TokenKind::Variable(field_name) = variable.kind else {
                    unreachable!()
                };
                self.expect(TokenKind::Semicolon, "';' after property declaration")?;
                fields.push(ClassField {
                    readonly: false,
                    name: field_name,
                    ty,
                    line,
                    column,
                });
            }
        }
        self.advance();
        Ok(ClassDecl {
            type_params: std::mem::take(&mut self.type_params),
            implements,
            name,
            fields,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_enum(&mut self) -> Result<(String, Vec<String>), String> {
        self.advance();
        let (local_name, _) = self.identifier()?;
        let name = self.qualify_name(&local_name, false).to_ascii_lowercase();
        self.expect(TokenKind::LBrace, "'{' after enum name")?;
        let mut cases = Vec::new();
        while !self.same_kind(&TokenKind::RBrace) {
            if matches!(self.current().kind, TokenKind::Eof) {
                return Err(self.error("expected '}' before end of enum"));
            }
            if !self.eat_ident("case") {
                return Err(self.error("expected enum case"));
            }
            let (case, _) = self.identifier()?;
            if cases.iter().any(|known| known == &case) {
                return Err(self.error("duplicate enum case"));
            }
            cases.push(case);
            self.expect(TokenKind::Semicolon, "';' after enum case")?;
        }
        self.advance();
        Ok((name, cases))
    }

    fn parse_type(&mut self, allow_void: bool) -> Result<Type, String> {
        let nullable = self.eat(TokenKind::Question);
        let absolute = self.eat(TokenKind::Backslash);
        let (first, _) = self.identifier()?;
        let (name, _) = self.parse_qualified_tail(first)?;
        let builtin = !absolute && !name.contains('\\');
        if nullable && builtin && name.eq_ignore_ascii_case("void") {
            return Err(self.error("void cannot be nullable"));
        }
        match (builtin, name.to_ascii_lowercase().as_str()) {
            (true, "int") => Ok(Type::Int),
            (true, "bool") => Ok(Type::Bool),
            (true, "string") => Ok(Type::String),
            (true, "array") => {
                self.expect(TokenKind::Less, "'<' after array")?;
                let element = self.parse_type(false)?;
                self.expect(TokenKind::Greater, "'>' after array element type")?;
                Ok(Type::Array(Box::new(element)))
            }
            (true, "map") => {
                let token = self.expect(TokenKind::Less, "'<' after map")?;
                let key = self.parse_type(false)?;
                self.expect(TokenKind::Comma, "',' after map key type")?;
                let value = self.parse_type(false)?;
                self.expect(TokenKind::Greater, "'>' after map value type")?;
                match key {
                    Type::String => Ok(Type::Map(Box::new(value))),
                    Type::Parameter(_) => Ok(Type::Applied(Box::new(Application {
                        base: TypeConstructor::Map,
                        args: vec![key, value],
                        line: token.line,
                        column: token.column,
                    }))),
                    _ => Err(self.error("map keys must have type string")),
                }
            }
            (true, "void") if allow_void => Ok(Type::Void),
            (true, "void") => Err(self.error("parameters cannot have type void")),
            _ => self.named_type(&name, absolute),
        }
        .map(|ty| {
            if nullable {
                Type::Nullable(Box::new(ty))
            } else {
                ty
            }
        })
    }

    fn parse_namespace(&mut self) -> Result<(), String> {
        if self.eat(TokenKind::Semicolon) {
            self.namespace.clear();
            self.clear_imports();
            return Ok(());
        }
        let absolute = self.eat(TokenKind::Backslash);
        if absolute {
            return Err(self.error("namespace declaration cannot start with '\\'"));
        }
        let (first, _) = self.identifier()?;
        let (name, _) = self.parse_qualified_tail(first)?;
        self.expect(TokenKind::Semicolon, "';' after namespace declaration")?;
        self.namespace = name;
        self.clear_imports();
        Ok(())
    }

    fn parse_use(&mut self) -> Result<(), String> {
        let kind = if self.eat_ident("function") {
            1
        } else if self.eat_ident("const") {
            2
        } else {
            0
        };
        self.eat(TokenKind::Backslash);
        let (first, _) = self.identifier()?;
        let (name, _) = self.parse_qualified_tail(first)?;
        let alias = if self.eat_ident("as") {
            self.identifier()?.0
        } else {
            name.rsplit('\\').next().unwrap().to_string()
        };
        self.expect(TokenKind::Semicolon, "';' after use declaration")?;
        match kind {
            0 => self.class_imports.insert(alias.to_ascii_lowercase(), name),
            1 => self
                .function_imports
                .insert(alias.to_ascii_lowercase(), name),
            _ => self.constant_imports.insert(alias, name),
        };
        Ok(())
    }

    fn clear_imports(&mut self) {
        self.class_imports.clear();
        self.function_imports.clear();
        self.constant_imports.clear();
    }

    fn parse_qualified_tail(&mut self, mut name: String) -> Result<(String, bool), String> {
        while self.eat(TokenKind::Backslash) {
            let (next, _) = self.identifier()?;
            name.push('\\');
            name.push_str(&next);
        }
        Ok((name, false))
    }

    fn qualify_name(&self, name: &str, absolute: bool) -> String {
        if absolute || self.namespace.is_empty() {
            name.to_string()
        } else {
            format!("{}\\{name}", self.namespace)
        }
    }

    fn resolve_name(
        &self,
        name: &str,
        absolute: bool,
        imports: &HashMap<String, String>,
    ) -> String {
        if absolute {
            return name.to_string();
        }
        let mut parts = name.splitn(2, '\\');
        let first = parts.next().unwrap();
        if let Some(import) = imports.get(&first.to_ascii_lowercase()) {
            return match parts.next() {
                Some(rest) => format!("{import}\\{rest}"),
                None => import.clone(),
            };
        }
        self.qualify_name(name, false)
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(TokenKind::LBrace, "'{' to start a block")?;
        let mut statements = Vec::new();
        while !self.same_kind(&TokenKind::RBrace) {
            if matches!(self.current().kind, TokenKind::Eof) {
                return Err(self.error("expected '}' before end of file"));
            }
            self.parse_into(&mut statements)?;
        }
        self.advance();
        Ok(statements)
    }

    // Evaluate the iterable once. Advance before the user body so continue works.
    fn parse_into(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        if !self.eat_ident("foreach") {
            out.push(self.parse_statement()?);
            return Ok(());
        }
        let (line, column) = (self.current().line, self.current().column);
        let expr = |kind| Expr {
            kind,
            line,
            column,
            ty: Default::default(),
            callee: Default::default(),
        };
        let stmt = |kind| Stmt { kind, line, column };
        let var = |s: &String| expr(ExprKind::Variable(s.clone()));
        let array = format!("#items{}", self.pos);
        let index = format!("#index{}", self.pos);
        let end = format!("#end{}", self.pos);
        self.expect(TokenKind::LParen, "'('")?;
        let source = self.parse_expression(0)?;
        if !self.eat_ident("as") {
            return Err(self.error("expected as"));
        }
        let TokenKind::Variable(item) = self.advance().kind else {
            return Err(self.error("expected iteration variable"));
        };
        self.expect(TokenKind::RParen, "')'")?;
        out.push(stmt(StmtKind::Assign(array.clone(), source)));
        out.push(stmt(StmtKind::Assign(
            end.clone(),
            expr(ExprKind::Count(Box::new(var(&array)))),
        )));
        out.push(stmt(StmtKind::Assign(
            index.clone(),
            expr(ExprKind::Integer(0)),
        )));
        let test = expr(ExprKind::Binary(
            Box::new(var(&index)),
            BinaryOp::Less,
            Box::new(var(&end)),
        ));
        let read = expr(ExprKind::Index(array, Box::new(var(&index))));
        let next = expr(ExprKind::Binary(
            Box::new(var(&index)),
            BinaryOp::Add,
            Box::new(expr(ExprKind::Integer(1))),
        ));
        let mut body = vec![
            stmt(StmtKind::Assign(item, read)),
            stmt(StmtKind::Assign(index, next)),
        ];
        body.extend(self.parse_block()?);
        out.push(stmt(StmtKind::While(test, body)));
        Ok(())
    }

    fn parse_statement(&mut self) -> Result<Stmt, String> {
        let line = self.current().line;
        let column = self.current().column;
        let kind = if self.eat_ident("if") {
            self.expect(TokenKind::LParen, "'(' after if")?;
            let condition = self.parse_expression(0)?;
            self.expect(TokenKind::RParen, "')' after the if condition")?;
            let then_body = self.parse_block()?;
            let else_body = if self.eat_ident("elseif") {
                vec![self.parse_if_after_keyword()?]
            } else if self.eat_ident("else") {
                if self.eat_ident("if") {
                    vec![self.parse_if_after_keyword()?]
                } else {
                    self.parse_block()?
                }
            } else {
                Vec::new()
            };
            StmtKind::If(condition, then_body, else_body)
        } else if self.eat_ident("global") {
            return Err(format!(
                "{line}:{column}: global variables are not supported; pass values explicitly"
            ));
        } else if self.eat_ident("while") {
            self.expect(TokenKind::LParen, "'(' after while")?;
            let condition = self.parse_expression(0)?;
            self.expect(TokenKind::RParen, "')' after the while condition")?;
            let body = self.parse_block()?;
            StmtKind::While(condition, body)
        } else if self.eat_ident("for") {
            self.parse_for()?
        } else if self.eat_ident("break") {
            self.expect(TokenKind::Semicolon, "';' after break")?;
            StmtKind::Break
        } else if self.eat_ident("continue") {
            self.expect(TokenKind::Semicolon, "';' after continue")?;
            StmtKind::Continue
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
        } else if self.eat(TokenKind::PlusPlus) || self.eat(TokenKind::MinusMinus) {
            let increment = matches!(self.tokens[self.pos - 1].kind, TokenKind::PlusPlus);
            let target = self.expect(
                TokenKind::Variable(String::new()),
                "a variable after increment",
            )?;
            let TokenKind::Variable(name) = target.kind else {
                unreachable!()
            };
            self.expect(TokenKind::Semicolon, "';' after increment")?;
            StmtKind::Assign(
                name.clone(),
                self.updated_variable(name, increment, line, column),
            )
        } else if matches!(self.current().kind, TokenKind::Variable(_)) {
            let target = self.parse_prefix()?;
            if let Some((operator, _)) = self.compound_operator() {
                let ExprKind::Variable(ref name) = target.kind else {
                    return Err(self.error("compound assignment requires a local variable"));
                };
                let name = name.clone();
                let rhs = self.parse_expression(0)?;
                self.expect(TokenKind::Semicolon, "';'")?;
                StmtKind::Assign(
                    name,
                    Expr {
                        line,
                        column,
                        ty: Default::default(),
                        callee: Default::default(),
                        kind: ExprKind::Binary(Box::new(target), operator, Box::new(rhs)),
                    },
                )
            } else if self.eat(TokenKind::PlusPlus) || self.eat(TokenKind::MinusMinus) {
                let increment = matches!(self.tokens[self.pos - 1].kind, TokenKind::PlusPlus);
                self.expect(TokenKind::Semicolon, "';' after increment")?;
                let ExprKind::Variable(name) = target.kind else {
                    return Err(self.error("increment requires a local variable"));
                };
                StmtKind::Assign(
                    name.clone(),
                    self.updated_variable(name, increment, line, column),
                )
            } else if self.eat(TokenKind::Equal) {
                let value = self.parse_expression(0)?;
                self.expect(TokenKind::Semicolon, "';' after assignment")?;
                match target.kind {
                    ExprKind::Variable(name) => StmtKind::Assign(name, value),
                    ExprKind::Index(name, index) => {
                        StmtKind::IndexAssign(name, Some(*index), value)
                    }
                    ExprKind::Append(name) => StmtKind::IndexAssign(name, None, value),
                    ExprKind::Property(object, field) => {
                        StmtKind::PropertyAssign(object, field, value)
                    }
                    _ => return Err(format!("{line}:{column}: invalid assignment target")),
                }
            } else {
                let value = self.parse_expression_rest(target, 0)?;
                self.expect(TokenKind::Semicolon, "';' after expression")?;
                StmtKind::Expr(value)
            }
        } else {
            let value = self.parse_expression(0)?;
            self.expect(TokenKind::Semicolon, "';' after expression")?;
            StmtKind::Expr(value)
        };
        Ok(Stmt { kind, line, column })
    }

    fn parse_if_after_keyword(&mut self) -> Result<Stmt, String> {
        let line = self.current().line;
        let column = self.current().column;
        self.expect(TokenKind::LParen, "'(' after if")?;
        let condition = self.parse_expression(0)?;
        self.expect(TokenKind::RParen, "')' after the if condition")?;
        let then_body = self.parse_block()?;
        let else_body = if self.eat_ident("elseif") {
            vec![self.parse_if_after_keyword()?]
        } else if self.eat_ident("else") {
            if self.eat_ident("if") {
                vec![self.parse_if_after_keyword()?]
            } else {
                self.parse_block()?
            }
        } else {
            Vec::new()
        };
        Ok(Stmt {
            kind: StmtKind::If(condition, then_body, else_body),
            line,
            column,
        })
    }

    fn parse_for(&mut self) -> Result<StmtKind, String> {
        self.expect(TokenKind::LParen, "'(' after for")?;
        let init = if self.same_kind(&TokenKind::Semicolon) {
            Vec::new()
        } else {
            vec![self.parse_for_clause()?]
        };
        self.expect(TokenKind::Semicolon, "';' after for initializer")?;
        let condition = if self.same_kind(&TokenKind::Semicolon) {
            self.bool_expr(true)
        } else {
            self.parse_expression(0)?
        };
        self.expect(TokenKind::Semicolon, "';' after for condition")?;
        let step = if self.same_kind(&TokenKind::RParen) {
            Vec::new()
        } else {
            vec![self.parse_for_clause()?]
        };
        self.expect(TokenKind::RParen, "')' after for clauses")?;
        let body = self.parse_block()?;
        Ok(StmtKind::For(init, condition, step, body))
    }

    fn parse_for_clause(&mut self) -> Result<Stmt, String> {
        let line = self.current().line;
        let column = self.current().column;
        let kind = if self.eat(TokenKind::PlusPlus) || self.eat(TokenKind::MinusMinus) {
            let increment = matches!(self.tokens[self.pos - 1].kind, TokenKind::PlusPlus);
            let variable = self.expect(
                TokenKind::Variable(String::new()),
                "a variable after increment",
            )?;
            let TokenKind::Variable(name) = variable.kind else {
                unreachable!()
            };
            StmtKind::Assign(
                name.clone(),
                self.updated_variable(name, increment, line, column),
            )
        } else if matches!(self.current().kind, TokenKind::Variable(_)) {
            let target = self.parse_prefix()?;
            if let Some((operator, _)) = self.compound_operator() {
                let ExprKind::Variable(name) = target.kind.clone() else {
                    return Err(self.error("compound assignment requires a local variable"));
                };
                let rhs = self.parse_expression(0)?;
                StmtKind::Assign(name, self.binary_expr(target, operator, rhs, line, column))
            } else if self.eat(TokenKind::Equal) {
                let value = self.parse_expression(0)?;
                let ExprKind::Variable(name) = target.kind else {
                    return Err(self.error("invalid for initializer"));
                };
                StmtKind::Assign(name, value)
            } else if self.eat(TokenKind::PlusPlus) || self.eat(TokenKind::MinusMinus) {
                let increment = matches!(self.tokens[self.pos - 1].kind, TokenKind::PlusPlus);
                let ExprKind::Variable(name) = target.kind else {
                    return Err(self.error("increment requires a local variable"));
                };
                StmtKind::Assign(
                    name.clone(),
                    self.updated_variable(name, increment, line, column),
                )
            } else {
                StmtKind::Expr(self.parse_expression_rest(target, 0)?)
            }
        } else {
            StmtKind::Expr(self.parse_expression(0)?)
        };
        Ok(Stmt { kind, line, column })
    }

    fn bool_expr(&self, value: bool) -> Expr {
        Expr {
            kind: ExprKind::Bool(value),
            line: self.current().line,
            column: self.current().column,
            ty: Default::default(),
            callee: Default::default(),
        }
    }

    fn binary_expr(
        &self,
        left: Expr,
        operator: BinaryOp,
        right: Expr,
        line: usize,
        column: usize,
    ) -> Expr {
        Expr {
            kind: ExprKind::Binary(Box::new(left), operator, Box::new(right)),
            line,
            column,
            ty: Default::default(),
            callee: Default::default(),
        }
    }

    fn updated_variable(&self, name: String, increment: bool, line: usize, column: usize) -> Expr {
        self.binary_expr(
            Expr {
                kind: ExprKind::Variable(name),
                line,
                column,
                ty: Default::default(),
                callee: Default::default(),
            },
            if increment {
                BinaryOp::Add
            } else {
                BinaryOp::Subtract
            },
            Expr {
                kind: ExprKind::Integer(1),
                line,
                column,
                ty: Default::default(),
                callee: Default::default(),
            },
            line,
            column,
        )
    }

    fn compound_operator(&mut self) -> Option<(BinaryOp, bool)> {
        let operator = match self.current().kind {
            TokenKind::PlusEqual => BinaryOp::Add,
            TokenKind::MinusEqual => BinaryOp::Subtract,
            TokenKind::StarEqual => BinaryOp::Multiply,
            TokenKind::SlashEqual => BinaryOp::Divide,
            TokenKind::PercentEqual => BinaryOp::Modulo,
            TokenKind::DotEqual => BinaryOp::Concat,
            TokenKind::AndEqual => BinaryOp::And,
            TokenKind::OrEqual => BinaryOp::Or,
            TokenKind::QuestionQuestionEqual => BinaryOp::Coalesce,
            _ => return None,
        };
        self.advance();
        Some((operator, true))
    }

    fn parse_expression(&mut self, min_precedence: u8) -> Result<Expr, String> {
        let left = self.parse_prefix()?;
        self.parse_expression_rest(left, min_precedence)
    }

    fn parse_expression_rest(
        &mut self,
        mut left: Expr,
        min_precedence: u8,
    ) -> Result<Expr, String> {
        while let Some((operator, precedence)) = self.current_binary_op() {
            if precedence < min_precedence {
                break;
            }
            self.advance();
            let right = self
                .parse_expression(precedence + u8::from(!matches!(operator, BinaryOp::Coalesce)))?;
            let line = left.line;
            let column = left.column;
            left = Expr {
                ty: Default::default(),
                callee: Default::default(),
                kind: ExprKind::Binary(Box::new(left), operator, Box::new(right)),
                line,
                column,
            };
        }
        Ok(left)
    }

    fn current_binary_op(&self) -> Option<(BinaryOp, u8)> {
        Some(match self.current().kind {
            TokenKind::EqualEqual => (BinaryOp::Equal, 4),
            TokenKind::BangEqual => (BinaryOp::NotEqual, 4),
            TokenKind::StrictEqual => (BinaryOp::Equal, 4),
            TokenKind::StrictBangEqual => (BinaryOp::NotEqual, 4),
            TokenKind::OrOr => (BinaryOp::Or, 2),
            TokenKind::QuestionQuestion => (BinaryOp::Coalesce, 1),
            TokenKind::AndAnd => (BinaryOp::And, 3),
            TokenKind::Less => (BinaryOp::Less, 5),
            TokenKind::LessEqual => (BinaryOp::LessEqual, 5),
            TokenKind::Greater => (BinaryOp::Greater, 5),
            TokenKind::GreaterEqual => (BinaryOp::GreaterEqual, 5),
            TokenKind::Dot => (BinaryOp::Concat, 6),
            TokenKind::Plus => (BinaryOp::Add, 7),
            TokenKind::Minus => (BinaryOp::Subtract, 7),
            TokenKind::Star => (BinaryOp::Multiply, 8),
            TokenKind::Slash => (BinaryOp::Divide, 8),
            TokenKind::Percent => (BinaryOp::Modulo, 8),
            _ => return None,
        })
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let token = self.advance();
        let line = token.line;
        let column = token.column;
        let kind = match token.kind {
            TokenKind::Integer(value) => ExprKind::Integer(value),
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("null") => ExprKind::Null,
            TokenKind::String(value) => ExprKind::String(value),
            TokenKind::Interpolated(parts) => ExprKind::Interpolated(parts),
            TokenKind::Variable(name) => ExprKind::Variable(name),
            TokenKind::LBracket => {
                let kind = if self.same_kind(&TokenKind::RBracket) {
                    ExprKind::Array(Vec::new())
                } else {
                    let first = self.parse_expression(0)?;
                    if self.eat(TokenKind::DoubleArrow) {
                        let mut entries = vec![(first, self.parse_expression(0)?)];
                        while self.eat(TokenKind::Comma) {
                            if self.same_kind(&TokenKind::RBracket) {
                                break;
                            }
                            let key = self.parse_expression(0)?;
                            if !self.eat(TokenKind::DoubleArrow) {
                                return Err(self.error("map literal entries require '=>'"));
                            }
                            entries.push((key, self.parse_expression(0)?));
                        }
                        ExprKind::Map(entries)
                    } else {
                        let mut values = vec![first];
                        while self.eat(TokenKind::Comma) {
                            if self.same_kind(&TokenKind::RBracket) {
                                break;
                            }
                            let value = self.parse_expression(0)?;
                            if self.same_kind(&TokenKind::DoubleArrow) {
                                return Err(
                                    self.error("array and map literal entries cannot be mixed")
                                );
                            }
                            values.push(value);
                        }
                        ExprKind::Array(values)
                    }
                };
                self.expect(TokenKind::RBracket, "']' after array literal")?;
                kind
            }
            TokenKind::Bang => ExprKind::Unary(UnaryOp::Not, Box::new(self.parse_expression(9)?)),
            TokenKind::Minus => {
                ExprKind::Unary(UnaryOp::Negate, Box::new(self.parse_expression(9)?))
            }
            TokenKind::LParen => {
                let expr = self.parse_expression(0)?;
                self.expect(TokenKind::RParen, "')' after expression")?;
                return Ok(expr);
            }
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("true") => ExprKind::Bool(true),
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("false") => ExprKind::Bool(false),
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("new") => {
                let absolute = self.eat(TokenKind::Backslash);
                let (first, _) = self.identifier()?;
                let (class_name, _) = self.parse_qualified_tail(first)?;
                let ty = self.named_type(&class_name, absolute)?;
                let args = self.parse_arguments()?;
                match ty {
                    Type::Class(name) => ExprKind::New(name, args),
                    _ => ExprKind::Generic(GenericUse::Construct(ty), args),
                }
            }
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("match") => {
                self.parse_match_expression()?
            }
            TokenKind::Ident(name) => {
                let (name, _) = self.parse_qualified_tail(name)?;
                if self.eat(TokenKind::Colon) {
                    self.expect(TokenKind::Colon, "second ':' in enum case")?;
                    let (case, _) = self.identifier()?;
                    if self.type_params.contains(&name) {
                        ExprKind::Generic(GenericUse::Case(Type::Parameter(name), case), Vec::new())
                    } else {
                        ExprKind::EnumCase(
                            self.resolve_name(&name, false, &self.class_imports)
                                .to_ascii_lowercase(),
                            case,
                        )
                    }
                } else {
                    self.parse_call_or_constant(name, false)?
                }
            }
            TokenKind::Backslash => {
                let (first, _) = self.identifier()?;
                let (name, _) = self.parse_qualified_tail(first)?;
                if self.eat(TokenKind::Colon) {
                    self.expect(TokenKind::Colon, "second ':' in enum case")?;
                    let (case, _) = self.identifier()?;
                    ExprKind::EnumCase(
                        self.resolve_name(&name, true, &self.class_imports)
                            .to_ascii_lowercase(),
                        case,
                    )
                } else {
                    self.parse_call_or_constant(name, true)?
                }
            }
            other => {
                return Err(format!(
                    "{line}:{column}: expected an expression, got {other:?}"
                ));
            }
        };
        Ok(Expr {
            ty: Default::default(),
            callee: Default::default(),
            kind,
            line,
            column,
        })
    }

    fn parse_match_expression(&mut self) -> Result<ExprKind, String> {
        self.expect(TokenKind::LParen, "'(' after match")?;
        let subject = self.parse_expression(0)?;
        self.expect(TokenKind::RParen, "')' after match subject")?;
        self.expect(TokenKind::LBrace, "'{' after match subject")?;
        let mut arms = Vec::new();
        let mut default = None;
        while !self.same_kind(&TokenKind::RBrace) {
            if self.eat_ident("default") {
                if default.is_some() {
                    return Err(self.error("duplicate match default"));
                }
                self.expect(TokenKind::DoubleArrow, "'=>' after default")?;
                default = Some(self.parse_expression(0)?);
            } else {
                let mut patterns = vec![self.parse_expression(0)?];
                while self.eat(TokenKind::Comma) {
                    patterns.push(self.parse_expression(0)?);
                }
                self.expect(TokenKind::DoubleArrow, "'=>' after match condition")?;
                let value = self.parse_expression(0)?;
                arms.push((patterns, value));
            }
            if !self.eat(TokenKind::Comma) && !self.same_kind(&TokenKind::RBrace) {
                return Err(self.error("expected ',' between match arms"));
            }
        }
        self.advance();
        let default = default.ok_or_else(|| self.error("match requires a default arm"))?;
        Ok(ExprKind::Match(Box::new(subject), arms, Box::new(default)))
    }

    fn parse_call(&mut self, name: String) -> Result<ExprKind, String> {
        let mut args = self.parse_arguments()?;
        if name.eq_ignore_ascii_case("count") {
            if args.len() != 1 {
                return Err(self.error("count expects one array"));
            }
            return Ok(ExprKind::Count(Box::new(args.remove(0))));
        }
        Ok(ExprKind::Call(name, args))
    }

    fn parse_call_or_constant(&mut self, name: String, absolute: bool) -> Result<ExprKind, String> {
        // A less-than comparison is still possible until we see the call parentheses.
        if self.same_kind(&TokenKind::Less) {
            let checkpoint = self.pos;
            if let Ok(types) = self.parse_type_args()
                && self.same_kind(&TokenKind::LParen)
            {
                let target = if name.eq_ignore_ascii_case("ok") || name.eq_ignore_ascii_case("err")
                {
                    GenericUse::Result(name.eq_ignore_ascii_case("ok"), types)
                } else {
                    GenericUse::Call(
                        self.resolve_name(&name, absolute, &self.function_imports)
                            .to_ascii_lowercase(),
                        types,
                    )
                };
                return Ok(ExprKind::Generic(target, self.parse_arguments()?));
            }
            self.pos = checkpoint;
        }
        if self.same_kind(&TokenKind::LParen) {
            let name = if name.eq_ignore_ascii_case("count") {
                name
            } else {
                self.resolve_name(&name, absolute, &self.function_imports)
            };
            self.parse_call(name)
        } else {
            let resolved = if absolute {
                name.clone()
            } else if let Some(import) = self.constant_imports.get(&name) {
                import.clone()
            } else {
                self.qualify_name(&name, false)
            };
            Ok(ExprKind::Constant(resolved))
        }
    }

    fn parse_arguments(&mut self) -> Result<Vec<Expr>, String> {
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
        Ok(args)
    }

    fn parse_prefix(&mut self) -> Result<Expr, String> {
        let mut expression = self.parse_primary()?;
        let (line, column) = (expression.line, expression.column);
        loop {
            if self.eat(TokenKind::LBracket) {
                if self.eat(TokenKind::RBracket) {
                    let ExprKind::Variable(name) = expression.kind else {
                        return Err(format!(
                            "{line}:{column}: appending requires a local variable"
                        ));
                    };
                    expression.kind = ExprKind::Append(name);
                    continue;
                }
                let index = self.parse_expression(0)?;
                self.expect(TokenKind::RBracket, "']' after array index")?;
                expression.kind = match expression.kind {
                    ExprKind::Variable(name) => ExprKind::Index(name, Box::new(index)),
                    base => ExprKind::Lookup(
                        Box::new(Expr {
                            ty: Default::default(),
                            callee: Default::default(),
                            kind: base,
                            line,
                            column,
                        }),
                        Box::new(index),
                    ),
                };
            } else if self.eat(TokenKind::Arrow) {
                let (member, _) = self.identifier()?;
                if self.same_kind(&TokenKind::LParen) {
                    let args = self.parse_arguments()?;
                    expression = Expr {
                        ty: Default::default(),
                        callee: Default::default(),
                        kind: ExprKind::MethodCall(Box::new(expression), member, args),
                        line,
                        column,
                    };
                } else {
                    expression = Expr {
                        ty: Default::default(),
                        callee: Default::default(),
                        kind: ExprKind::Property(Box::new(expression), member),
                        line,
                        column,
                    };
                }
            } else {
                break;
            }
        }
        Ok(expression)
    }
}

#[cfg(test)]
mod tests {
    use super::Parser;
    use crate::{
        ast::{Expr, ExprKind, Program, StmtKind, Type},
        lexer::Lexer,
    };

    fn parse(source: &str) -> Program {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse_program().unwrap()
    }

    fn parse_result(source: &str) -> Result<Program, String> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse_program()
    }

    #[test]
    fn builtin_type_names_are_case_insensitive() {
        let program = parse(
            "<?php function typed(iNt $count, BoOl $enabled, STRING $label): InT { return $count; }",
        );
        let function = &program.functions[0];

        assert_eq!(function.params[0].1, Type::Int);
        assert_eq!(function.params[1].1, Type::Bool);
        assert_eq!(function.params[2].1, Type::String);
        assert_eq!(function.return_type, Type::Int);
    }

    #[test]
    fn integer_and_boolean_are_class_names_not_type_aliases() {
        let program = parse(
            "<?php
            class Integer {}
            class Boolean {}
            function typed(integer $count, boolean $enabled): boolean { return $enabled; }
            ",
        );
        let function = &program.functions[0];

        assert_eq!(function.params[0].1, Type::Class("integer".to_string()));
        assert_eq!(function.params[1].1, Type::Class("boolean".to_string()));
        assert_eq!(function.return_type, Type::Class("boolean".to_string()));
    }

    #[test]
    fn parses_v02_expressions_constants_nullable_and_for() {
        let program = parse(
            "<?php
            namespace Demo;
            const LIMIT = 3;
            function run(?int $value): ?int {
                for ($i = 0; $i < LIMIT; $i++) {
                    if ($i == 1) { continue; }
                    $value ??= $i;
                }
                return match ($value) { null => 0, default => $value };
            }",
        );
        assert_eq!(program.constants[0].0, "Demo\\LIMIT");
        assert!(matches!(
            program.functions[0].params[0].1,
            Type::Nullable(_)
        ));
        assert!(matches!(
            program.functions[0].return_type,
            Type::Nullable(_)
        ));
        assert!(matches!(
            program.functions[0].body[0].kind,
            StmtKind::For(_, _, _, _)
        ));
        assert!(matches!(
            program.functions[0].body[1].kind,
            StmtKind::Return(Some(Expr {
                kind: ExprKind::Match(_, _, _),
                ..
            }))
        ));
    }

    #[test]
    fn resolves_class_function_and_constant_imports() {
        let program = parse(
            "<?php
            namespace App;
            use Vendor\\Package\\Thing as Thing;
            use function Vendor\\Helpers\\make;
            use const Vendor\\Limits\\MAX;
            function run(Thing $value): Thing {
                return make(MAX);
            }",
        );
        assert_eq!(
            program.functions[0].params[0].1,
            Type::Class("vendor\\package\\thing".to_string())
        );
        assert_eq!(
            program.functions[0].return_type,
            Type::Class("vendor\\package\\thing".to_string())
        );
        let StmtKind::Return(Some(Expr {
            kind: ExprKind::Call(name, args),
            ..
        })) = &program.functions[0].body[0].kind
        else {
            panic!("expected imported function and constant");
        };
        assert_eq!(name, "Vendor\\Helpers\\make");
        assert!(matches!(
            args.as_slice(),
            [Expr {
                kind: ExprKind::Constant(constant),
                ..
            }] if constant == "Vendor\\Limits\\MAX"
        ));
    }

    #[test]
    fn namespace_changes_reset_imports_and_absolute_names() {
        let program = parse(
            "<?php
            namespace First;
            use Vendor\\Thing;
            namespace Second;
            function run(Thing $value): \\Global\\Thing {
                return \\Global\\make(Thing);
            }",
        );
        assert_eq!(
            program.functions[0].params[0].1,
            Type::Class("second\\thing".to_string())
        );
        assert_eq!(
            program.functions[0].return_type,
            Type::Class("global\\thing".to_string())
        );
        let StmtKind::Return(Some(Expr {
            kind: ExprKind::Call(name, args),
            ..
        })) = &program.functions[0].body[0].kind
        else {
            panic!("expected absolute function and constant");
        };
        assert_eq!(name, "Global\\make");
        assert!(matches!(
            args.as_slice(),
            [Expr {
                kind: ExprKind::Constant(constant),
                ..
            }] if constant == "Second\\Thing"
        ));
    }

    #[test]
    fn parses_enums_and_enum_cases() {
        let program = parse(
            "<?php namespace Demo; enum Color { case Red; case Blue; }
             function pick(): Color { return Color::Red; }",
        );
        assert_eq!(
            program.enums.get("demo\\color"),
            Some(&vec!["Red".to_string(), "Blue".to_string()])
        );
        assert_eq!(
            program.functions[0].return_type,
            Type::Class("demo\\color".to_string())
        );
        assert!(matches!(
            program.functions[0].body[0].kind,
            StmtKind::Return(Some(Expr {
                kind: ExprKind::EnumCase(ref name, ref case),
                ..
            })) if name == "demo\\color" && case == "Red"
        ));
    }

    #[test]
    fn parses_maps_and_nested_array_types() {
        let program = parse(
            "<?php function values(map<string, array<array<int>>> $values):
             map<string, array<int>> { return [\"x\" => [[1]]]; }",
        );
        assert!(matches!(program.functions[0].params[0].1, Type::Map(_)));
        assert!(matches!(
            program.functions[0].body[0].kind,
            StmtKind::Return(Some(Expr {
                kind: ExprKind::Map(_),
                ..
            }))
        ));
    }

    #[test]
    fn rejects_mixed_array_and_map_literals() {
        assert!(
            parse_result("<?php function values(): array<int> { return [1, \"x\" => 2]; }")
                .is_err()
        );
    }

    #[test]
    fn parses_chained_lookups_after_variables_and_properties() {
        let program = parse(
            "<?php function read(array<array<int>> $arr, Thing $obj): int {
                echo $obj->values[1];
                return $arr[0][1];
            }",
        );
        assert!(matches!(
            &program.functions[0].body[0].kind,
            StmtKind::Echo(values) if matches!(
                values.as_slice(),
                [Expr { kind: ExprKind::Lookup(_, _), .. }]
            )
        ));
        assert!(matches!(
            program.functions[0].body[1].kind,
            StmtKind::Return(Some(Expr {
                kind: ExprKind::Lookup(_, _),
                ..
            }))
        ));
    }
}
