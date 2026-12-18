use crate::lexer::{Token, TokenKind};
use std::collections::HashMap;

#[derive(Clone, Debug)]
struct Method {
    name: String,
    params: Vec<Vec<TokenKind>>,
    return_type: Vec<TokenKind>,
}

#[derive(Clone, Debug)]
struct Interface {
    name: String,
    methods: Vec<Method>,
    start: usize,
    end: usize,
}

#[derive(Clone, Debug)]
struct Class {
    name: String,
    start: usize,
    implements: Vec<String>,
    body_start: usize,
    body_end: usize,
}

/// Expand interfaces before parsing the token stream.
///
/// Interfaces are compile-time contracts only. Each interface-typed parameter
/// is replaced by its sole implementing class; multiple implementations are
/// rejected because this pass intentionally does not introduce dynamic
/// dispatch.
pub(crate) struct Expansion {
    pub(crate) tokens: Vec<Token>,
    pub(crate) types: HashMap<String, crate::ast::Type>,
}

pub(crate) fn expand(tokens: Vec<Token>) -> Result<Expansion, String> {
    let interfaces = collect_interfaces(&tokens)?;
    let classes = collect_classes(&tokens)?;
    let mut known = std::collections::HashSet::new();
    for iface in &interfaces {
        if !known.insert(key(&iface.name)) {
            return Err(location(&tokens[iface.start], "duplicate interface"));
        }
    }
    for class in &classes {
        for name in &class.implements {
            if !known.contains(&key(name)) {
                return Err(location(
                    &tokens[class.body_start],
                    &format!("unknown interface {name}"),
                ));
            }
        }
    }
    if interfaces.is_empty() {
        return Ok(Expansion {
            tokens,
            types: HashMap::new(),
        });
    }
    validate_implementations(&tokens, &interfaces, &classes)?;

    let mut implementations = HashMap::new();
    let mut interface_types = HashMap::new();
    for interface in &interfaces {
        let matches: Vec<&Class> = classes
            .iter()
            .filter(|class| {
                class
                    .implements
                    .iter()
                    .any(|name| same(name, &interface.name))
            })
            .collect();
        if matches.is_empty() {
            return Err(format!(
                "interface '{}' has no implementation",
                interface.name
            ));
        }
        if matches.len() > 1 {
            return Err(format!(
                "interface '{}' has ambiguous implementations",
                interface.name
            ));
        }
        let synthetic = format!("#phc_interface_{}", interface_types.len());
        implementations.insert(key(&interface.name), synthetic.clone());
        interface_types.insert(
            synthetic,
            crate::ast::Type::Interface(
                key(&interface.name),
                key(&matches[0].name),
                interface.methods.iter().map(|m| m.name.clone()).collect(),
            ),
        );
    }

    let interface_ranges: Vec<(usize, usize)> = interfaces
        .iter()
        .map(|item| (item.start, item.end))
        .collect();
    let mut output = Vec::with_capacity(tokens.len());
    let mut index = 0;
    while index < tokens.len() {
        if interface_ranges
            .iter()
            .any(|(start, end)| index >= *start && index < *end)
        {
            index += 1;
            continue;
        }
        if let Some(class) = classes.iter().find(|class| class.start == index) {
            // `class ... implements ... {` becomes `class ... {`.
            let name_end = index + 2;
            output.extend(tokens[index..name_end].iter().cloned());
            index = class.body_start;
        }
        if let Some((replacement, next)) =
            specialize_parameter_type(&tokens, index, &implementations)
        {
            output.extend(replacement);
            index = next;
        } else {
            output.push(tokens[index].clone());
            index += 1;
        }
    }

    Ok(Expansion {
        tokens: output,
        types: interface_types,
    })
}

fn collect_interfaces(tokens: &[Token]) -> Result<Vec<Interface>, String> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if !is_ident(&tokens[i], "interface") {
            i += 1;
            continue;
        }
        let start = i;
        let name = qualified_at(tokens, i, &ident_at(tokens, i + 1, "interface name")?);
        let brace = expect_kind(tokens, i + 2, TokenKind::LBrace, "'{' after interface name")?;
        let end = matching_brace(tokens, brace)?;
        let mut methods = Vec::new();
        i = brace + 1;
        while i < end {
            if !is_ident(&tokens[i], "public") {
                return Err(location(&tokens[i], "interface methods must be public"));
            }
            if !is_ident_at(tokens, i + 1, "function") {
                return Err(location(&tokens[i], "expected interface method"));
            }
            let (method, next) = parse_method(tokens, i + 1, end, false)?;
            methods.push(method);
            i = next;
        }
        result.push(Interface {
            name,
            methods,
            start,
            end: end + 1,
        });
        i = end + 1;
    }
    Ok(result)
}

fn collect_classes(tokens: &[Token]) -> Result<Vec<Class>, String> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if !is_ident(&tokens[i], "class") {
            i += 1;
            continue;
        }
        let name = qualified_at(tokens, i, &ident_at(tokens, i + 1, "class name")?);
        let start = i;
        let mut j = i + 2;
        let mut implements = Vec::new();
        if is_ident_at(tokens, j, "implements") {
            j += 1;
            loop {
                let (raw, next) = read_name(tokens, j)
                    .ok_or_else(|| location(&tokens[j], "expected implemented interface name"))?;
                implements.push(resolve_at(tokens, i, &raw));
                j = next;
                if !matches!(tokens.get(j).map(|t| &t.kind), Some(TokenKind::Comma)) {
                    break;
                }
                j += 1;
            }
        }
        let body_start = expect_kind(tokens, j, TokenKind::LBrace, "'{' after class declaration")?;
        let body_end = matching_brace(tokens, body_start)?;
        result.push(Class {
            name,
            start,
            implements,
            body_start,
            body_end,
        });
        i = body_end + 1;
    }
    Ok(result)
}

fn validate_implementations(
    tokens: &[Token],
    interfaces: &[Interface],
    classes: &[Class],
) -> Result<(), String> {
    for interface in interfaces {
        for class in classes.iter().filter(|class| {
            class
                .implements
                .iter()
                .any(|name| same(name, &interface.name))
        }) {
            let mut methods = HashMap::new();
            let mut i = class.body_start + 1;
            while i < class.body_end {
                let function = if is_ident(&tokens[i], "function") {
                    Some(i)
                } else if is_ident(&tokens[i], "public") && is_ident_at(tokens, i + 1, "function") {
                    Some(i + 1)
                } else {
                    None
                };
                if let Some(function) = function {
                    let (method, next) = parse_method(tokens, function, class.body_end, true)?;
                    methods.insert(key(&method.name), method);
                    i = next;
                } else {
                    i += 1;
                }
            }
            for required in &interface.methods {
                let Some(actual) = methods.get(&key(&required.name)) else {
                    return Err(format!(
                        "class '{}' does not implement '{}::{}'",
                        class.name, interface.name, required.name
                    ));
                };
                if !method_matches(actual, required) {
                    return Err(format!(
                        "class '{}' method '{}' does not match interface '{}'",
                        class.name, required.name, interface.name
                    ));
                }
            }
        }
    }
    Ok(())
}

fn parse_method(
    tokens: &[Token],
    function: usize,
    limit: usize,
    has_body: bool,
) -> Result<(Method, usize), String> {
    let name = ident_at(tokens, function + 1, "method name")?;
    let open = expect_kind(
        tokens,
        function + 2,
        TokenKind::LParen,
        "'(' after method name",
    )?;
    let close = matching_paren(tokens, open, limit)?;
    let mut params = Vec::new();
    let mut i = open + 1;
    while i < close {
        let start = i;
        while i < close && !matches!(tokens[i].kind, TokenKind::Variable(_)) {
            i += 1;
        }
        if i == close {
            return Err(location(&tokens[start], "expected parameter variable"));
        }
        params.push(resolve_signature_type(tokens, start, i, function));
        i += 1;
        if i < close && !matches!(tokens[i].kind, TokenKind::Comma) {
            return Err(location(&tokens[i], "expected ',' between parameters"));
        }
        i += usize::from(i < close);
    }
    let return_start = if has_body && name.eq_ignore_ascii_case("__construct") {
        close + 1
    } else {
        expect_kind(
            tokens,
            close + 1,
            TokenKind::Colon,
            "':' before return type",
        )? + 1
    };
    let mut end = return_start;
    while end < limit && !matches!(tokens[end].kind, TokenKind::Semicolon | TokenKind::LBrace) {
        end += 1;
    }
    let return_type = resolve_signature_type(tokens, return_start, end, function);
    if has_body {
        if end >= limit || !matches!(tokens[end].kind, TokenKind::LBrace) {
            return Err(location(&tokens[function], "expected method body"));
        }
        Ok((
            Method {
                name,
                params,
                return_type,
            },
            matching_brace(tokens, end)? + 1,
        ))
    } else {
        if end >= limit || !matches!(tokens[end].kind, TokenKind::Semicolon) {
            return Err(location(&tokens[function], "interface methods require ';'"));
        }
        Ok((
            Method {
                name,
                params,
                return_type,
            },
            end + 1,
        ))
    }
}

fn resolve_signature_type(
    tokens: &[Token],
    start: usize,
    end: usize,
    scope: usize,
) -> Vec<TokenKind> {
    let mut result = Vec::new();
    let mut i = start;
    while i < end {
        if let Some((name, next)) = read_name(tokens, i)
            && next <= end
        {
            let builtin = [
                "int", "bool", "string", "array", "map", "void", "public", "readonly",
            ]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known));
            result.push(TokenKind::Ident(if builtin {
                name
            } else {
                resolve_at(tokens, scope, &name)
            }));
            i = next;
        } else {
            result.push(tokens[i].kind.clone());
            i += 1;
        }
    }
    result
}

fn specialize_parameter_type(
    tokens: &[Token],
    index: usize,
    implementations: &HashMap<String, String>,
) -> Option<(Vec<Token>, usize)> {
    if !matches!(
        tokens.get(index).map(|t| &t.kind),
        Some(TokenKind::Ident(_) | TokenKind::Backslash)
    ) {
        return None;
    }
    if index > 0
        && (matches!(tokens[index - 1].kind, TokenKind::Backslash)
            || matches!(tokens[index].kind, TokenKind::Backslash)
                && matches!(tokens[index - 1].kind, TokenKind::Ident(_)))
    {
        return None;
    }
    let (name, after) = read_name(tokens, index)?;
    let class = implementations.get(&key(&resolve_at(tokens, index, &name)))?;
    let next = tokens.get(after)?;
    if !matches!(next.kind, TokenKind::Variable(_)) || !is_function_parameter(tokens, index) {
        return None;
    }
    let mut replacement = tokens[index..=index].to_vec();
    replacement[0].kind = TokenKind::Ident(class.clone());
    Some((replacement, after))
}

fn read_name(tokens: &[Token], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    let mut name = String::new();
    if matches!(tokens.get(i)?.kind, TokenKind::Backslash) {
        name.push('\\');
        i += 1;
    }
    let TokenKind::Ident(first) = &tokens.get(i)?.kind else {
        return None;
    };
    name.push_str(first);
    i += 1;
    while matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Backslash)) {
        let TokenKind::Ident(part) = &tokens.get(i + 1)?.kind else {
            return None;
        };
        name.push('\\');
        name.push_str(part);
        i += 2;
    }
    Some((name, i))
}

fn scope_at(tokens: &[Token], end: usize) -> (String, HashMap<String, String>) {
    let mut namespace = String::new();
    let mut imports = HashMap::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < end {
        if depth == 0 && is_ident(&tokens[i], "namespace") {
            imports.clear();
            if let Some((name, next)) = read_name(tokens, i + 1) {
                namespace = name;
                i = next;
            } else {
                namespace.clear();
                i += 1;
            }
        } else if depth == 0
            && is_ident(&tokens[i], "use")
            && !is_ident_at(tokens, i + 1, "function")
            && !is_ident_at(tokens, i + 1, "const")
        {
            if let Some((name, next)) = read_name(tokens, i + 1) {
                let mut alias = name.rsplit('\\').next().unwrap().to_owned();
                i = next;
                if is_ident_at(tokens, i, "as")
                    && let Some(TokenKind::Ident(value)) = tokens.get(i + 1).map(|t| &t.kind)
                {
                    alias = value.clone();
                    i += 2;
                }
                imports.insert(key(&alias), name.trim_start_matches('\\').to_owned());
            } else {
                i += 1;
            }
        } else {
            match tokens[i].kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
    }
    (namespace, imports)
}

fn qualified_at(tokens: &[Token], index: usize, name: &str) -> String {
    let (namespace, _) = scope_at(tokens, index);
    if namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}\\{name}")
    }
}

fn resolve_at(tokens: &[Token], index: usize, name: &str) -> String {
    if let Some(absolute) = name.strip_prefix('\\') {
        return absolute.to_owned();
    }
    let (namespace, imports) = scope_at(tokens, index);
    let (first, tail) = name.split_once('\\').unwrap_or((name, ""));
    if let Some(import) = imports.get(&key(first)) {
        return if tail.is_empty() {
            import.clone()
        } else {
            format!("{import}\\{tail}")
        };
    }
    if namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}\\{name}")
    }
}

fn method_matches(left: &Method, right: &Method) -> bool {
    same(&left.name, &right.name)
        && left.params.len() == right.params.len()
        && left
            .params
            .iter()
            .zip(&right.params)
            .all(|(left, right)| token_kinds_match(left, right))
        && token_kinds_match(&left.return_type, &right.return_type)
}

fn token_kinds_match(left: &[TokenKind], right: &[TokenKind]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| match (left, right) {
                (TokenKind::Ident(left), TokenKind::Ident(right)) => same(left, right),
                (TokenKind::Variable(left), TokenKind::Variable(right)) => left == right,
                (left, right) => std::mem::discriminant(left) == std::mem::discriminant(right),
            })
}

fn is_function_parameter(tokens: &[Token], index: usize) -> bool {
    let mut i = index;
    while i > 0 {
        i -= 1;
        match tokens[i].kind {
            TokenKind::LParen => {
                return i > 0
                    && (is_ident(&tokens[i - 1], "function")
                        || (i > 1 && is_ident(&tokens[i - 2], "function")));
            }
            TokenKind::Semicolon | TokenKind::LBrace | TokenKind::RBrace => return false,
            _ => {}
        }
    }
    false
}

fn matching_brace(tokens: &[Token], open: usize) -> Result<usize, String> {
    matching(tokens, open, &TokenKind::LBrace, &TokenKind::RBrace)
}

fn matching_paren(tokens: &[Token], open: usize, limit: usize) -> Result<usize, String> {
    matching(
        &tokens[..limit],
        open,
        &TokenKind::LParen,
        &TokenKind::RParen,
    )
}

fn matching(
    tokens: &[Token],
    open: usize,
    left: &TokenKind,
    right: &TokenKind,
) -> Result<usize, String> {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        if std::mem::discriminant(&token.kind) == std::mem::discriminant(left) {
            depth += 1;
        } else if std::mem::discriminant(&token.kind) == std::mem::discriminant(right) {
            depth -= 1;
            if depth == 0 {
                return Ok(i);
            }
        }
    }
    Err(location(&tokens[open], "unterminated declaration"))
}

fn expect_kind(
    tokens: &[Token],
    index: usize,
    kind: TokenKind,
    what: &str,
) -> Result<usize, String> {
    if tokens
        .get(index)
        .is_some_and(|token| std::mem::discriminant(&token.kind) == std::mem::discriminant(&kind))
    {
        Ok(index)
    } else {
        Err(tokens
            .get(index)
            .map_or_else(|| format!("expected {what}"), |token| location(token, what)))
    }
}

fn ident_at(tokens: &[Token], index: usize, what: &str) -> Result<String, String> {
    match tokens.get(index).map(|token| &token.kind) {
        Some(TokenKind::Ident(name)) => Ok(name.clone()),
        Some(token) => Err(location(
            tokens.get(index).unwrap(),
            &format!("expected {what}, got {token:?}"),
        )),
        None => Err(format!("expected {what}")),
    }
}

fn is_ident(token: &Token, wanted: &str) -> bool {
    matches!(&token.kind, TokenKind::Ident(name) if same(name, wanted))
}

fn is_ident_at(tokens: &[Token], index: usize, wanted: &str) -> bool {
    tokens
        .get(index)
        .is_some_and(|token| is_ident(token, wanted))
}

fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn location(token: &Token, message: &str) -> String {
    format!("{}:{}: {message}", token.line, token.column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;

    fn kinds(source: &str) -> Vec<TokenKind> {
        expand(Lexer::new(source).tokenize().unwrap())
            .unwrap()
            .tokens
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn specializes_unique_implementation() {
        let output = kinds(
            "<?php interface Name { public function f(int $x): int; }
             class A implements Name { public function f(int $x): int { return $x; } }
             function use_name(Name $value): int { return $value->f(1); }",
        );
        assert!(output.windows(2).any(|pair| {
            matches!(&pair[0], TokenKind::Ident(name) if name == "#phc_interface_0")
                && matches!(&pair[1], TokenKind::Variable(name) if name == "value")
        }));
        assert!(
            !output
                .iter()
                .any(|token| matches!(token,TokenKind::Ident(s) if s=="interface"))
        );
        assert!(
            !output
                .iter()
                .any(|token| matches!(token,TokenKind::Ident(s) if s=="implements"))
        );
    }

    #[test]
    fn rejects_ambiguous_implementation() {
        let tokens = Lexer::new(
            "<?php interface N { public function f(): int; }
             class A implements N { public function f(): int { return 1; } }
             class B implements N { public function f(): int { return 1; } }",
        )
        .tokenize()
        .unwrap();
        assert!(expand(tokens).is_err());
    }
}
