use crate::{
    ast::*,
    lexer::{Token, TokenKind},
};
pub(crate) struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    namespace: String,
}

impl Parser {
    pub(crate) fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            namespace: String::new(),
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
        let mut statements = Vec::new();
        while !matches!(self.current().kind, TokenKind::Eof) {
            if self.eat_ident("namespace") {
                self.parse_namespace()?;
            } else if self.is_ident("class") {
                classes.push(self.parse_class(&mut functions)?);
            } else if self.is_ident("function") {
                functions.push(self.parse_function()?);
            } else {
                self.parse_into(&mut statements)?;
            }
        }
        Ok(Program {
            functions,
            classes,
            statements,
        })
    }

    fn parse_function(&mut self) -> Result<Function, String> {
        self.parse_function_for(None, &mut Vec::new())
    }

    fn parse_function_for(
        &mut self,
        owner_class: Option<String>,
        fields: &mut Vec<ClassField>,
    ) -> Result<Function, String> {
        let start = self.advance();
        let (name, _) = self.identifier()?;
        if owner_class.is_none() && name.eq_ignore_ascii_case("count") {
            return Err(self.error("count is reserved for arrays"));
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
        let body = self.parse_block()?;
        Ok(Function {
            name,
            owner_class,
            params,
            return_type,
            body,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_class(&mut self, functions: &mut Vec<Function>) -> Result<ClassDecl, String> {
        let start = self.advance();
        let (local_name, _) = self.identifier()?;
        let name = self.qualify_name(&local_name, false).to_ascii_lowercase();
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
                let method = self.parse_function_for(Some(name.clone()), &mut fields)?;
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
            name,
            fields,
            line: start.line,
            column: start.column,
        })
    }

    fn parse_type(&mut self, allow_void: bool) -> Result<Type, String> {
        let absolute = self.eat(TokenKind::Backslash);
        let (first, _) = self.identifier()?;
        let (name, _) = self.parse_qualified_tail(first)?;
        let builtin = !absolute && !name.contains('\\');
        match (builtin, name.to_ascii_lowercase().as_str()) {
            (true, "int") => Ok(Type::Int),
            (true, "bool") => Ok(Type::Bool),
            (true, "string") => Ok(Type::String),
            (true, "array") => {
                self.expect(TokenKind::Less, "'<' after array")?;
                let element = self.parse_type(false)?;
                self.expect(TokenKind::Greater, "'>' after array element type")?;
                Type::array_of(&element)
                    .ok_or_else(|| self.error("arrays currently support scalar or class elements"))
            }
            (true, "void") if allow_void => Ok(Type::Void),
            (true, "void") => Err(self.error("parameters cannot have type void")),
            _ => Ok(Type::Class(
                self.qualify_name(&name, absolute).to_ascii_lowercase(),
            )),
        }
    }

    fn parse_namespace(&mut self) -> Result<(), String> {
        if self.eat(TokenKind::Semicolon) {
            self.namespace.clear();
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
        Ok(())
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
            let else_body = if self.eat_ident("else") {
                self.parse_block()?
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
        } else if matches!(self.current().kind, TokenKind::Variable(_)) {
            let target = self.parse_prefix()?;
            if self.eat(TokenKind::PlusEqual) {
                let ExprKind::Variable(ref name) = target.kind else {
                    return Err(self.error("+= requires a local variable"));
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
                        kind: ExprKind::Binary(Box::new(target), BinaryOp::Add, Box::new(rhs)),
                    },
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
            let right = self.parse_expression(precedence + 1)?;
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
            TokenKind::Interpolated(parts) => ExprKind::Interpolated(parts),
            TokenKind::Variable(name) => return self.parse_variable_prefix(name, line, column),
            TokenKind::LBracket => {
                let mut values = Vec::new();
                if !self.same_kind(&TokenKind::RBracket) {
                    loop {
                        values.push(self.parse_expression(0)?);
                        if !self.eat(TokenKind::Comma) {
                            break;
                        }
                        if self.same_kind(&TokenKind::RBracket) {
                            break;
                        }
                    }
                }
                self.expect(TokenKind::RBracket, "']' after array literal")?;
                ExprKind::Array(values)
            }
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
            TokenKind::Ident(name) if name.eq_ignore_ascii_case("new") => {
                let absolute = self.eat(TokenKind::Backslash);
                let (first, _) = self.identifier()?;
                let (class_name, _) = self.parse_qualified_tail(first)?;
                let class_name = self
                    .qualify_name(&class_name, absolute)
                    .to_ascii_lowercase();
                let args = self.parse_arguments()?;
                ExprKind::New(class_name, args)
            }
            TokenKind::Ident(name) => {
                let (name, _) = self.parse_qualified_tail(name)?;
                let name = if name.eq_ignore_ascii_case("count") {
                    name
                } else {
                    self.qualify_name(&name, false)
                };
                self.parse_call(name)?
            }
            TokenKind::Backslash => {
                let (first, _) = self.identifier()?;
                let (name, _) = self.parse_qualified_tail(first)?;
                let name = self.qualify_name(&name, true);
                self.parse_call(name)?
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

    fn parse_variable_prefix(
        &mut self,
        name: String,
        line: usize,
        column: usize,
    ) -> Result<Expr, String> {
        let mut expression = Expr {
            ty: Default::default(),
            callee: Default::default(),
            kind: ExprKind::Variable(name),
            line,
            column,
        };
        loop {
            if self.eat(TokenKind::LBracket) {
                let name = match &expression.kind {
                    ExprKind::Variable(name) => name.clone(),
                    _ => {
                        return Err(format!(
                            "{line}:{column}: indexing a temporary value is unsupported"
                        ));
                    }
                };
                if self.eat(TokenKind::RBracket) {
                    expression.kind = ExprKind::Append(name);
                    continue;
                }
                let index = self.parse_expression(0)?;
                self.expect(TokenKind::RBracket, "']' after array index")?;
                expression.kind = ExprKind::Index(name, Box::new(index));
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
        ast::{Program, Type},
        lexer::Lexer,
    };

    fn parse(source: &str) -> Program {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse_program().unwrap()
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
}
