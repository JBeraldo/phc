use crate::ast::StringPart;
#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TokenKind {
    Ident(String),
    Variable(String),
    Integer(i64),
    String(String),
    Interpolated(Vec<StringPart>),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semicolon,
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    PercentEqual,
    DotEqual,
    AndEqual,
    OrEqual,
    QuestionQuestionEqual,
    Plus,
    PlusPlus,
    Minus,
    MinusMinus,
    Star,
    Slash,
    Percent,
    Dot,
    Bang,
    Equal,
    EqualEqual,
    StrictEqual,
    BangEqual,
    StrictBangEqual,
    AndAnd,
    OrOr,
    QuestionQuestion,
    Question,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Arrow,
    DoubleArrow,
    Backslash,
    Eof,
}

pub(crate) struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
    php_started: bool,
    php_ended: bool,
    close_tag_pending: bool,
    last_was_semicolon: bool,
}

impl Lexer {
    pub(crate) fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
            php_started: false,
            php_ended: false,
            close_tag_pending: false,
            last_was_semicolon: false,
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
            if !self.php_started {
                if self.current().is_none() {
                    return Err("1:1: expected '<?php'".into());
                }
                if self.starts_with("<?php") && self.peek(5).is_none_or(|c| !is_ident_continue(c)) {
                    for _ in 0..5 {
                        self.advance();
                    }
                    self.php_started = true;
                } else if self.current().is_some_and(char::is_whitespace) {
                    self.advance();
                } else {
                    return Err(format!(
                        "{}:{}: expected '<?php' before source",
                        self.line, self.column
                    ));
                }
            } else if self.php_ended {
                if self.current().is_some_and(char::is_whitespace) {
                    self.advance();
                } else if self.current().is_none() {
                    return Ok(());
                } else {
                    return Err(format!(
                        "{}:{}: code outside PHP tags is not supported",
                        self.line, self.column
                    ));
                }
            } else if self.starts_with("<?php") {
                return Err(format!(
                    "{}:{}: nested PHP opening tag",
                    self.line, self.column
                ));
            } else if self.starts_with("?>") {
                self.advance();
                self.advance();
                self.php_ended = true;
                self.close_tag_pending = !self.last_was_semicolon;
                if self.close_tag_pending {
                    return Ok(());
                }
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
        if self.close_tag_pending {
            self.close_tag_pending = false;
            self.last_was_semicolon = true;
            return Ok(Token {
                kind: TokenKind::Semicolon,
                line,
                column,
            });
        }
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
            if is_superglobal(&name) {
                return Err(format!(
                    "{line}:{column}: PHP superglobal '${name}' is not supported; pass values explicitly"
                ));
            }
            TokenKind::Variable(name)
        } else if ch.is_ascii_digit() {
            let mut digits = String::new();
            digits.push(self.advance().unwrap());
            if digits == "0" {
                if self.current() == Some('x') || self.current() == Some('X') {
                    self.advance();
                    let start = self.pos;
                    while self.current().is_some_and(|c| c.is_ascii_hexdigit()) {
                        digits.push(self.advance().unwrap());
                    }
                    if self.pos == start {
                        return Err(format!("{line}:{column}: expected hexadecimal digits"));
                    }
                    if self.current().is_some_and(is_ident_continue) {
                        return Err(format!(
                            "{line}:{column}: invalid hexadecimal integer literal"
                        ));
                    }
                    let value = i64::from_str_radix(&digits[1..], 16).map_err(|_| {
                        format!(
                            "{line}:{column}: integer literal is outside the signed 64-bit range"
                        )
                    })?;
                    TokenKind::Integer(value)
                } else if self.current() == Some('b') || self.current() == Some('B') {
                    self.advance();
                    let start = self.pos;
                    while self.current().is_some_and(|c| c == '0' || c == '1') {
                        digits.push(self.advance().unwrap());
                    }
                    if self.pos == start {
                        return Err(format!("{line}:{column}: expected binary digits"));
                    }
                    if self.current().is_some_and(is_ident_continue) {
                        return Err(format!("{line}:{column}: invalid binary integer literal"));
                    }
                    let value = i64::from_str_radix(&digits[1..], 2).map_err(|_| {
                        format!(
                            "{line}:{column}: integer literal is outside the signed 64-bit range"
                        )
                    })?;
                    TokenKind::Integer(value)
                } else {
                    while self.current().is_some_and(|c| c.is_ascii_digit()) {
                        digits.push(self.advance().unwrap());
                    }
                    if digits.len() > 1 && digits.chars().any(|c| c > '7') {
                        return Err(format!("{line}:{column}: invalid octal integer literal"));
                    }
                    let radix = if digits.len() > 1 { 8 } else { 10 };
                    let value = i64::from_str_radix(&digits, radix).map_err(|_| {
                        format!(
                            "{line}:{column}: integer literal is outside the signed 64-bit range"
                        )
                    })?;
                    TokenKind::Integer(value)
                }
            } else {
                while self.current().is_some_and(|c| c.is_ascii_digit()) {
                    digits.push(self.advance().unwrap());
                }
                let value = digits.parse::<i64>().map_err(|_| {
                    format!("{line}:{column}: integer literal is outside the signed 64-bit range")
                })?;
                TokenKind::Integer(value)
            }
        } else if is_ident_start(ch) {
            let mut name = String::new();
            while self.current().is_some_and(is_ident_continue) {
                name.push(self.advance().unwrap());
            }
            TokenKind::Ident(name)
        } else if ch == '\'' || ch == '"' {
            self.advance();
            let interpolate = ch == '"';
            let mut literal = String::new();
            let mut parts = Vec::new();
            loop {
                if interpolate && self.current() == Some('{') && self.peek(1) == Some('$') {
                    self.advance();
                    self.advance();
                    let Some(first) = self.current() else {
                        return Err(format!(
                            "{line}:{column}: unterminated string interpolation"
                        ));
                    };
                    if !is_ident_start(first) {
                        return Err(format!("{line}:{column}: unsupported string interpolation"));
                    }
                    let mut name = String::new();
                    while self.current().is_some_and(is_ident_continue) {
                        name.push(self.advance().unwrap());
                    }
                    if self.current() != Some('}') {
                        return Err(format!("{line}:{column}: unsupported string interpolation"));
                    }
                    self.advance();
                    if is_superglobal(&name) {
                        return Err(format!(
                            "{line}:{column}: PHP superglobal '${name}' is not supported; pass values explicitly"
                        ));
                    }
                    if !literal.is_empty() {
                        parts.push(StringPart::Text(std::mem::take(&mut literal)));
                    }
                    parts.push(StringPart::Variable(name));
                    continue;
                }
                if interpolate && self.current() == Some('$') {
                    if self.peek(1) == Some('{') {
                        self.advance();
                        self.advance();
                        let Some(first) = self.current() else {
                            return Err(format!(
                                "{line}:{column}: unterminated string interpolation"
                            ));
                        };
                        if !is_ident_start(first) {
                            return Err(format!(
                                "{line}:{column}: unsupported string interpolation"
                            ));
                        }
                        let mut name = String::new();
                        while self.current().is_some_and(is_ident_continue) {
                            name.push(self.advance().unwrap());
                        }
                        if self.current() != Some('}') {
                            return Err(format!(
                                "{line}:{column}: unsupported string interpolation"
                            ));
                        }
                        self.advance();
                        if is_superglobal(&name) {
                            return Err(format!(
                                "{line}:{column}: PHP superglobal '${name}' is not supported; pass values explicitly"
                            ));
                        }
                        if !literal.is_empty() {
                            parts.push(StringPart::Text(std::mem::take(&mut literal)));
                        }
                        parts.push(StringPart::Variable(name));
                        continue;
                    }
                    if !self.peek(1).is_some_and(is_ident_start) {
                        literal.push(self.advance().unwrap());
                        continue;
                    }
                    if !literal.is_empty() {
                        parts.push(StringPart::Text(std::mem::take(&mut literal)));
                    }
                    self.advance();
                    let mut name = String::new();
                    while self.current().is_some_and(is_ident_continue) {
                        name.push(self.advance().unwrap());
                    }
                    if self.current() == Some('[') || self.starts_with("->") {
                        return Err(format!("{line}:{column}: unsupported string interpolation"));
                    }
                    if is_superglobal(&name) {
                        return Err(format!(
                            "{line}:{column}: PHP superglobal '${name}' is not supported; pass values explicitly"
                        ));
                    }
                    parts.push(StringPart::Variable(name));
                    continue;
                }
                match self.advance() {
                    None => return Err(format!("{line}:{column}: unterminated string literal")),
                    Some(c) if c == ch => break,
                    Some('\\') => match self.advance() {
                        None => return Err(format!("{line}:{column}: unterminated string escape")),
                        Some('n') if interpolate => literal.push('\n'),
                        Some('r') if interpolate => literal.push('\r'),
                        Some('t') if interpolate => literal.push('\t'),
                        Some('v') if interpolate => literal.push('\u{b}'),
                        Some('f') if interpolate => literal.push('\u{c}'),
                        Some('\\') => literal.push('\\'),
                        Some('"') if interpolate => literal.push('"'),
                        Some('\'') if !interpolate => literal.push('\''),
                        Some('$') if interpolate => literal.push('$'),
                        Some(other) => {
                            literal.push('\\');
                            literal.push(other);
                        }
                    },
                    Some(c) => literal.push(c),
                }
            }
            if interpolate && !parts.is_empty() {
                if !literal.is_empty() {
                    parts.push(StringPart::Text(literal));
                }
                TokenKind::Interpolated(parts)
            } else {
                TokenKind::String(literal)
            }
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
                '[' => {
                    self.advance();
                    TokenKind::LBracket
                }
                ']' => {
                    self.advance();
                    TokenKind::RBracket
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
                    if self.current() == Some('+') {
                        self.advance();
                        TokenKind::PlusPlus
                    } else if self.current() == Some('=') {
                        self.advance();
                        TokenKind::PlusEqual
                    } else {
                        TokenKind::Plus
                    }
                }
                '-' => {
                    self.advance();
                    if self.current() == Some('-') {
                        self.advance();
                        TokenKind::MinusMinus
                    } else if self.current() == Some('=') {
                        self.advance();
                        TokenKind::MinusEqual
                    } else if self.current() == Some('>') {
                        self.advance();
                        TokenKind::Arrow
                    } else {
                        TokenKind::Minus
                    }
                }
                '*' => {
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::StarEqual
                    } else {
                        TokenKind::Star
                    }
                }
                '/' => {
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::SlashEqual
                    } else {
                        TokenKind::Slash
                    }
                }
                '%' => {
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::PercentEqual
                    } else {
                        TokenKind::Percent
                    }
                }
                '.' => {
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::DotEqual
                    } else {
                        TokenKind::Dot
                    }
                }
                '!' if self.peek(1) == Some('=') && self.peek(2) == Some('=') => {
                    self.advance();
                    self.advance();
                    self.advance();
                    TokenKind::StrictBangEqual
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
                '=' if self.peek(1) == Some('=') && self.peek(2) == Some('=') => {
                    self.advance();
                    self.advance();
                    self.advance();
                    TokenKind::StrictEqual
                }
                '=' if self.peek(1) == Some('=') => {
                    self.advance();
                    self.advance();
                    TokenKind::EqualEqual
                }
                '=' => {
                    self.advance();
                    if self.current() == Some('>') {
                        self.advance();
                        TokenKind::DoubleArrow
                    } else {
                        TokenKind::Equal
                    }
                }
                '&' if self.peek(1) == Some('&') => {
                    self.advance();
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::AndEqual
                    } else {
                        TokenKind::AndAnd
                    }
                }
                '|' if self.peek(1) == Some('|') => {
                    self.advance();
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::OrEqual
                    } else {
                        TokenKind::OrOr
                    }
                }
                '?' if self.peek(1) == Some('?') => {
                    self.advance();
                    self.advance();
                    if self.current() == Some('=') {
                        self.advance();
                        TokenKind::QuestionQuestionEqual
                    } else {
                        TokenKind::QuestionQuestion
                    }
                }
                '?' => {
                    self.advance();
                    TokenKind::Question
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
                '\\' => {
                    self.advance();
                    TokenKind::Backslash
                }
                _ => return Err(format!("{line}:{column}: unexpected character {ch:?}")),
            }
        };
        self.last_was_semicolon = matches!(kind, TokenKind::Semicolon);
        Ok(Token { kind, line, column })
    }

    pub(crate) fn tokenize(mut self) -> Result<Vec<Token>, String> {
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

fn is_superglobal(name: &str) -> bool {
    matches!(
        name,
        "GLOBALS"
            | "_SERVER"
            | "_GET"
            | "_POST"
            | "_FILES"
            | "_COOKIE"
            | "_SESSION"
            | "_REQUEST"
            | "_ENV"
    )
}

#[cfg(test)]
mod tests {
    use super::{Lexer, StringPart, TokenKind};

    fn tokenize(source: &str) -> Vec<TokenKind> {
        Lexer::new(source)
            .tokenize()
            .unwrap()
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn php_tags_define_source_boundaries_and_close_statement() {
        let tokens = tokenize(" \n<?php $value = 012 ?> \n");
        assert!(matches!(tokens[0], TokenKind::Variable(ref name) if name == "value"));
        assert!(matches!(tokens[2], TokenKind::Integer(10)));
        assert!(matches!(tokens[3], TokenKind::Semicolon));
        assert!(matches!(tokens[4], TokenKind::Eof));

        assert!(Lexer::new("$value = 1").tokenize().is_err());
        assert!(
            Lexer::new("<?php $value = 1 ?> trailing")
                .tokenize()
                .is_err()
        );
    }

    #[test]
    fn line_comments_end_at_newline() {
        let tokens = tokenize("<?php // comment\n$value = 1; # rest\n$value = 2;");
        assert_eq!(
            tokens
                .iter()
                .filter(|token| matches!(token, TokenKind::Variable(_)))
                .count(),
            2
        );
    }

    #[test]
    fn escapes_are_quote_specific() {
        let tokens = tokenize(r#"<?php 'a\n\'\\' "a\n\'\\\"$""#);
        assert!(matches!(tokens[0], TokenKind::String(ref value) if value == r"a\n'\"));
        assert!(matches!(tokens[1], TokenKind::String(ref value) if value == "a\n\\'\\\"$"));
    }

    #[test]
    fn braced_interpolation_accepts_only_simple_variables() {
        let tokens = tokenize(r#"<?php "{$name} ${other}""#);
        assert!(matches!(
            tokens[0],
            TokenKind::Interpolated(ref parts)
                if matches!(&parts[0], StringPart::Variable(name) if name == "name")
                    && matches!(&parts[1], StringPart::Text(text) if text == " ")
                    && matches!(&parts[2], StringPart::Variable(name) if name == "other")
        ));
        assert!(Lexer::new(r#"<?php "$value->field""#).tokenize().is_err());
        assert!(Lexer::new(r#"<?php "{$value[0]}""#).tokenize().is_err());
    }

    #[test]
    fn integer_bases_reject_invalid_digits() {
        let tokens = tokenize("<?php 012 0x10 0b11");
        assert!(matches!(tokens[0], TokenKind::Integer(10)));
        assert!(matches!(tokens[1], TokenKind::Integer(16)));
        assert!(matches!(tokens[2], TokenKind::Integer(3)));
        assert!(Lexer::new("<?php 078").tokenize().is_err());
        assert!(Lexer::new("<?php 0b102").tokenize().is_err());
    }

    #[test]
    fn v02_operators_are_longest_match_tokens() {
        let tokens =
            tokenize("<?php . % && || ?? == != === !== += -= *= /= %= .= &&= ||= ??= ++ -- => ?");
        assert!(matches!(tokens[0], TokenKind::Dot));
        assert!(matches!(tokens[1], TokenKind::Percent));
        assert!(matches!(tokens[2], TokenKind::AndAnd));
        assert!(matches!(tokens[3], TokenKind::OrOr));
        assert!(matches!(tokens[4], TokenKind::QuestionQuestion));
        assert!(matches!(tokens[5], TokenKind::EqualEqual));
        assert!(matches!(tokens[6], TokenKind::BangEqual));
        assert!(matches!(tokens[7], TokenKind::StrictEqual));
        assert!(matches!(tokens[8], TokenKind::StrictBangEqual));
        assert!(matches!(tokens[9], TokenKind::PlusEqual));
        assert!(matches!(tokens[18], TokenKind::PlusPlus));
        assert!(matches!(tokens[19], TokenKind::MinusMinus));
        assert!(matches!(tokens[20], TokenKind::DoubleArrow));
        assert!(matches!(tokens[21], TokenKind::Question));
    }
}
