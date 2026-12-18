//! Token-level generic expansion.
//!
//! Generic declarations are removed and their requested specializations are
//! appended before EOF.  A specialization name is stable and deliberately
//! boring (`Box<int>` becomes `Box__int`), which also keeps it a valid PHP
//! identifier for the existing parser.

use crate::lexer::{Token, TokenKind};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone)]
struct Generic {
    name: String,
    params: Vec<String>,
    tokens: Vec<Token>,
    kind: GenericKind,
    context: Vec<Token>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GenericKind {
    Function,
    Class,
}

#[derive(Clone)]
struct Request {
    name: String,
    args: Vec<Vec<Token>>,
    context: Vec<Token>,
}

/// Expand generic functions/classes and generic type uses in `tokens`.
pub(crate) fn expand(tokens: Vec<Token>) -> Result<Vec<Token>, String> {
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(&token.kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("new")) {
            continue;
        }
        let mut i = index + 1;
        let mut final_name = None;
        while let Some(next) = tokens.get(i) {
            match &next.kind {
                TokenKind::Backslash => i += 1,
                TokenKind::Ident(name) => {
                    final_name = Some(name.as_str());
                    i += 1;
                }
                _ => break,
            }
        }
        if final_name.is_some_and(|name| {
            (name == "Result" && matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Less)))
                || name.to_ascii_lowercase().starts_with("result__")
        }) {
            return Err(at(
                &tokens,
                index,
                "Result values must be constructed with ok or err",
            ));
        }
    }
    let (functions, mut classes, declarations) = collect(&tokens)?;
    if classes.contains_key("Result") {
        return Err("the generic type name Result is reserved".into());
    }
    classes
        .entry("Result".into())
        .or_insert_with(builtin_result);
    for generic in functions
        .values()
        .chain(classes.values())
        .filter(|g| !g.context.is_empty())
    {
        let replacement = Token {
            kind: TokenKind::Ident("int".into()),
            ..generic.tokens[0].clone()
        };
        let map: HashMap<_, _> = generic
            .params
            .iter()
            .map(|name| (name.clone(), vec![replacement.clone()]))
            .collect();
        let mut body = substitute(&generic.tokens, &map);
        strip_decl_generic_args(&mut body)?;
        let mut unit = generic.context.clone();
        unit.extend(rewrite_all(&body, &HashMap::new(), &functions, &classes)?);
        unit.push(Token {
            kind: TokenKind::Eof,
            ..replacement
        });
        crate::parser::Parser::new(unit).parse_program()?;
    }
    let mut requests = VecDeque::new();
    let mut seen = HashSet::new();
    let mut names = HashMap::new();
    let mut reserved = HashSet::new();
    let mut i = 0;
    let mut brace_depth = 0usize;
    while i < tokens.len() {
        if declarations.contains(&i) {
            i = declaration_end(&tokens, i)?;
            continue;
        }
        if brace_depth == 0
            && matches!(&tokens[i].kind, TokenKind::Ident(k) if k.eq_ignore_ascii_case("function") || k.eq_ignore_ascii_case("class"))
            && let Some(TokenKind::Ident(name)) = tokens.get(i + 1).map(|t| &t.kind)
        {
            reserved.insert(name.clone());
        }
        match tokens[i].kind {
            TokenKind::LBrace => brace_depth += 1,
            TokenKind::RBrace => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }

    let mut raw = Vec::new();
    i = 0;
    while i < tokens.len() {
        if declarations.contains(&i) {
            i = declaration_end(&tokens, i)?;
        } else {
            raw.push(tokens[i].clone());
            i += 1;
        }
    }

    // Discover while angle arguments still exist. Rewriting first loses the
    // information needed to request the corresponding declarations.
    discover_requests(&raw, &functions, &classes, &mut requests)?;
    let mut initial = rewrite_all(&raw, &HashMap::new(), &functions, &classes)?;
    let eof = initial.pop().filter(|t| matches!(t.kind, TokenKind::Eof));

    while let Some(request) = requests.pop_front() {
        if !request.args.is_empty() && request.args.iter().any(|arg| arg.is_empty()) {
            return Err(format!("{} has an empty type argument", request.name));
        }
        for arg in &request.args {
            validate_type_argument(arg)?;
        }
        let builtin =
            request.name == "Result" && classes.get("Result").is_some_and(|g| g.context.is_empty());
        let context_key = if builtin {
            format!(
                "{:?}",
                request
                    .context
                    .iter()
                    .take_while(|t| !matches!(t.kind, TokenKind::Semicolon))
                    .map(|t| &t.kind)
                    .collect::<Vec<_>>()
            )
        } else {
            String::new()
        };
        let key = format!(
            "{}<{}>{context_key}",
            request.name,
            canonical_args(&request.args)
        );
        if !seen.insert(key) {
            continue;
        }
        if seen.len() > 256 {
            return Err("generic specialization limit exceeded (256)".into());
        }
        if let Some(origin) = request.args.first().and_then(|arg| arg.first()) {
            let make = |kind| Token {
                kind,
                ..origin.clone()
            };
            let mut validation = vec![
                make(TokenKind::Ident("function".into())),
                make(TokenKind::Ident(format!("#phc_typecheck_{}", seen.len()))),
                make(TokenKind::LParen),
            ];
            for (index, arg) in request.args.iter().enumerate() {
                if index > 0 {
                    validation.push(make(TokenKind::Comma));
                }
                validation.extend(arg.iter().cloned());
                validation.push(make(TokenKind::Variable(format!("type{index}"))));
            }
            validation.extend([
                make(TokenKind::RParen),
                make(TokenKind::Colon),
                make(TokenKind::Ident("void".into())),
                make(TokenKind::LBrace),
                make(TokenKind::RBrace),
            ]);
            initial.extend(request.context.clone());
            initial.extend(rewrite_all(
                &validation,
                &HashMap::new(),
                &functions,
                &classes,
            )?);
        }
        let generic = functions
            .get(&request.name)
            .or_else(|| classes.get(&request.name))
            .ok_or_else(|| format!("unknown generic '{}'", request.name))?;
        if request.args.len() != generic.params.len() {
            return Err(format!(
                "{} '{}' expects {} type argument(s), got {}",
                match generic.kind {
                    GenericKind::Function => "generic function",
                    GenericKind::Class => "generic class",
                },
                generic.name,
                generic.params.len(),
                request.args.len()
            ));
        }
        let specialized = specialized_name(&generic.name, &request.args);
        let signature = format!("{}<{}>", request.name, canonical_args(&request.args));
        if let Some(previous) =
            names.insert(format!("{context_key}:{specialized}"), signature.clone())
            && previous != signature
        {
            return Err(format!(
                "generic specialization name collision: '{specialized}'"
            ));
        }
        if reserved.contains(&specialized) {
            return Err(format!(
                "generic specialization '{specialized}' conflicts with existing declaration"
            ));
        }
        let map: HashMap<_, _> = generic
            .params
            .iter()
            .cloned()
            .zip(request.args.iter().cloned())
            .collect();
        let mut body = generic.tokens.clone();
        replace_decl_name(&mut body, &generic.name, &specialized);
        body = substitute(&body, &map);
        strip_decl_generic_args(&mut body)?;
        let mut scoped_body = if builtin {
            request.context.clone()
        } else {
            generic.context.clone()
        };
        scoped_body.extend(body.clone());
        discover_requests(&scoped_body, &functions, &classes, &mut requests)?;
        body = rewrite_all(&body, &HashMap::new(), &functions, &classes)?;
        initial.extend(if builtin {
            request.context.clone()
        } else {
            generic.context.clone()
        });
        initial.extend(body);
        if generic.name == "Result" && generic.context.is_empty() {
            initial.extend(rewrite_all(
                &result_helpers(&request.args, &specialized),
                &HashMap::new(),
                &functions,
                &classes,
            )?);
        }
    }

    if let Some(eof) = eof {
        initial.push(eof);
    }
    Ok(initial)
}

fn validate_type_argument(tokens: &[Token]) -> Result<(), String> {
    fn parse(tokens: &[Token], position: &mut usize) -> bool {
        if matches!(
            tokens.get(*position).map(|t| &t.kind),
            Some(TokenKind::Question)
        ) {
            *position += 1;
        }
        if matches!(
            tokens.get(*position).map(|t| &t.kind),
            Some(TokenKind::Backslash)
        ) {
            *position += 1;
        }
        let Some(Token {
            kind: TokenKind::Ident(name),
            ..
        }) = tokens.get(*position)
        else {
            return false;
        };
        if name.eq_ignore_ascii_case("void") || name.eq_ignore_ascii_case("null") {
            return false;
        }
        *position += 1;
        while matches!(
            tokens.get(*position).map(|t| &t.kind),
            Some(TokenKind::Backslash)
        ) {
            *position += 1;
            if !matches!(
                tokens.get(*position).map(|t| &t.kind),
                Some(TokenKind::Ident(_))
            ) {
                return false;
            }
            *position += 1;
        }
        if matches!(
            tokens.get(*position).map(|t| &t.kind),
            Some(TokenKind::Less)
        ) {
            *position += 1;
            if !parse(tokens, position) {
                return false;
            }
            while matches!(
                tokens.get(*position).map(|t| &t.kind),
                Some(TokenKind::Comma)
            ) {
                *position += 1;
                if !parse(tokens, position) {
                    return false;
                }
            }
            if !matches!(
                tokens.get(*position).map(|t| &t.kind),
                Some(TokenKind::Greater)
            ) {
                return false;
            }
            *position += 1;
        }
        true
    }
    let mut position = 0;
    if !parse(tokens, &mut position) || position != tokens.len() {
        return Err(at(tokens, 0, "expected a type argument"));
    }
    Ok(())
}

type Templates = HashMap<String, Generic>;
fn collect(tokens: &[Token]) -> Result<(Templates, Templates, HashSet<usize>), String> {
    let mut functions = HashMap::new();
    let mut classes = HashMap::new();
    let mut declarations = HashSet::new();
    let mut i = 0;
    let mut depth = 0usize;
    while i + 2 < tokens.len() {
        if matches!(tokens[i].kind, TokenKind::LBrace) {
            depth += 1;
            i += 1;
            continue;
        }
        if matches!(tokens[i].kind, TokenKind::RBrace) {
            depth = depth.saturating_sub(1);
            i += 1;
            continue;
        }
        let kind = match &tokens[i].kind {
            TokenKind::Ident(s) if s.eq_ignore_ascii_case("function") => GenericKind::Function,
            TokenKind::Ident(s) if s.eq_ignore_ascii_case("class") => GenericKind::Class,
            _ => {
                i += 1;
                continue;
            }
        };
        let Some(TokenKind::Ident(name)) = tokens.get(i + 1).map(|t| &t.kind) else {
            i += 1;
            continue;
        };
        if !matches!(tokens[i + 2].kind, TokenKind::Less) {
            i += 1;
            continue;
        }
        if depth != 0 {
            return Err(at(
                tokens,
                i,
                "generic declarations are only supported at namespace scope",
            ));
        }
        let (params, after) = angle_args(tokens, i + 2)?;
        if params
            .iter()
            .any(|p| p.len() != 1 || !matches!(p[0].kind, TokenKind::Ident(_)))
        {
            return Err(at(tokens, i + 2, "generic parameters must be identifiers"));
        }
        let params: Vec<String> = params
            .into_iter()
            .map(|p| match p[0].kind.clone() {
                TokenKind::Ident(s) => s,
                _ => unreachable!(),
            })
            .collect();
        let mut unique = HashSet::new();
        if params
            .iter()
            .any(|param| !unique.insert(param.to_ascii_lowercase()))
        {
            return Err(at(tokens, i + 2, "duplicate generic parameter"));
        }
        let end = if kind == GenericKind::Class {
            block_end(tokens, after, "generic class body")?
        } else {
            // Find function body; parameter and return types may contain arrays.
            let brace = find_token(tokens, after, TokenDiscriminant::LBrace)
                .ok_or_else(|| at(tokens, after, "expected generic function body"))?;
            block_end(tokens, brace, "generic function body")?
        };
        let generic = Generic {
            name: name.clone(),
            params,
            tokens: tokens[i..end].to_vec(),
            kind,
            context: declaration_context(tokens, i),
        };
        if kind == GenericKind::Function {
            if functions.insert(name.clone(), generic).is_some() {
                return Err(at(tokens, i, "duplicate generic function"));
            }
        } else {
            if classes.insert(name.clone(), generic).is_some() {
                return Err(at(tokens, i, "duplicate generic class"));
            }
        }
        declarations.insert(i);
        i = end;
    }
    Ok((functions, classes, declarations))
}

fn declaration_context(tokens: &[Token], end: usize) -> Vec<Token> {
    let mut context = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < end {
        if depth == 0
            && matches!(&tokens[i].kind, TokenKind::Ident(name) if name.eq_ignore_ascii_case("namespace") || name.eq_ignore_ascii_case("use"))
        {
            let namespace = matches!(&tokens[i].kind, TokenKind::Ident(name) if name.eq_ignore_ascii_case("namespace"));
            if namespace {
                context.clear();
            }
            while i < end {
                context.push(tokens[i].clone());
                let done = matches!(tokens[i].kind, TokenKind::Semicolon);
                i += 1;
                if done {
                    break;
                }
            }
            continue;
        }
        match tokens[i].kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    if !context
        .iter()
        .any(|t| matches!(&t.kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("namespace")))
    {
        let token = &tokens[end];
        context.splice(
            0..0,
            [
                Token {
                    kind: TokenKind::Ident("namespace".into()),
                    ..token.clone()
                },
                Token {
                    kind: TokenKind::Semicolon,
                    ..token.clone()
                },
            ],
        );
    }
    context
}

fn rewrite_all(
    input: &[Token],
    map: &HashMap<String, Vec<Token>>,
    functions: &HashMap<String, Generic>,
    classes: &HashMap<String, Generic>,
) -> Result<Vec<Token>, String> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < input.len() {
        let (part, next) = rewrite(input, i, input.len(), map, functions, classes)?;
        result.extend(part);
        i = next;
    }
    Ok(result)
}

fn rewrite(
    input: &[Token],
    start: usize,
    end: usize,
    map: &HashMap<String, Vec<Token>>,
    functions: &HashMap<String, Generic>,
    classes: &HashMap<String, Generic>,
) -> Result<(Vec<Token>, usize), String> {
    let mut out = Vec::new();
    let mut i = start;
    while i < end {
        let token = &input[i];
        if let TokenKind::Ident(name) = &token.kind {
            if let Some(replacement) = map.get(name) {
                out.extend(replacement.clone());
                i += 1;
                continue;
            }
            if i + 1 < end && matches!(input[i + 1].kind, TokenKind::Less) {
                let known_function = functions.contains_key(name);
                let known_class = classes.contains_key(name) || name == "Result";
                if (known_function || known_class || name == "ok" || name == "err")
                    && let Ok((args, next)) = angle_args(input, i + 1)
                {
                    let args = args
                        .iter()
                        .map(|arg| substitute(arg, map))
                        .collect::<Vec<_>>();
                    if !valid_generic_use(input, i, next, known_function, known_class, name) {
                        out.push(token.clone());
                        i += 1;
                        continue;
                    }
                    if name == "ok" || name == "err" {
                        let (lowered, after_call) =
                            lower_result_constructor(input, next, &args, name == "ok")?;
                        out.extend(rewrite_all(&lowered, map, functions, classes)?);
                        i = after_call;
                        continue;
                    }
                    out.push(Token {
                        kind: TokenKind::Ident(specialized_name(name, &args)),
                        ..token.clone()
                    });
                    i = next;
                    continue;
                }
            }
        }
        out.push(token.clone());
        i += 1;
    }
    Ok((out, i))
}

fn discover_requests(
    tokens: &[Token],
    functions: &HashMap<String, Generic>,
    classes: &HashMap<String, Generic>,
    queue: &mut VecDeque<Request>,
) -> Result<(), String> {
    let mut i = 0;
    while i + 1 < tokens.len() {
        if let TokenKind::Ident(name) = &tokens[i].kind {
            let known_function = functions.contains_key(name);
            let known_class = classes.contains_key(name) || name == "Result";
            if matches!(tokens[i + 1].kind, TokenKind::Less)
                && (known_function || known_class || name == "ok" || name == "err")
                && let Ok((args, next)) = angle_args(tokens, i + 1)
                && valid_generic_use(tokens, i, next, known_function, known_class, name)
            {
                let target = if name == "ok" || name == "err" {
                    "Result"
                } else {
                    name
                };
                for arg in &args {
                    let mut scoped = declaration_context(tokens, i);
                    scoped.extend(arg.iter().cloned());
                    scoped.push(Token {
                        kind: TokenKind::Semicolon,
                        ..tokens[i].clone()
                    });
                    discover_requests(&scoped, functions, classes, queue)?;
                }
                queue.push_back(Request {
                    name: target.into(),
                    args,
                    context: declaration_context(tokens, i),
                });
                i = next;
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

fn valid_generic_use(
    tokens: &[Token],
    start: usize,
    after_args: usize,
    is_function: bool,
    is_class: bool,
    name: &str,
) -> bool {
    if name == "ok" || name == "err" || is_function {
        return matches!(
            tokens.get(after_args).map(|t| &t.kind),
            Some(TokenKind::LParen)
        );
    }
    if !is_class {
        return false;
    }
    let construction = start > 0
        && matches!(&tokens[start - 1].kind, TokenKind::Ident(word) if word.eq_ignore_ascii_case("new"));
    construction
        && matches!(
            tokens.get(after_args).map(|t| &t.kind),
            Some(TokenKind::LParen)
        )
        || matches!(
            tokens.get(after_args).map(|t| &t.kind),
            Some(TokenKind::Variable(_))
        )
        || matches!(
            tokens.get(after_args).map(|t| &t.kind),
            Some(
                TokenKind::LParen
                    | TokenKind::Comma
                    | TokenKind::RParen
                    | TokenKind::LBrace
                    | TokenKind::Semicolon
                    | TokenKind::Greater
            )
        )
}

fn lower_result_constructor(
    tokens: &[Token],
    after_types: usize,
    args: &[Vec<Token>],
    is_ok: bool,
) -> Result<(Vec<Token>, usize), String> {
    if !matches!(
        tokens.get(after_types).map(|t| &t.kind),
        Some(TokenKind::LParen)
    ) {
        return Err(at(
            tokens,
            after_types,
            "expected '(' after ok/err type arguments",
        ));
    }
    let close = matching_paren(tokens, after_types)?;
    let values = split_call_args(tokens, after_types + 1, close)?;
    if values.len() != 1 {
        return Err(at(tokens, after_types, "ok/err expects exactly one value"));
    }
    let loc = tokens[after_types].clone();
    let mut lowered = vec![
        Token {
            kind: TokenKind::Ident(format!(
                "__phc_{}_{}",
                if is_ok { "ok" } else { "err" },
                specialized_name("Result", args)
            )),
            ..loc.clone()
        },
        Token {
            kind: TokenKind::LParen,
            ..loc.clone()
        },
    ];
    lowered.extend_from_slice(&tokens[values[0].0..values[0].1]);
    lowered.push(Token {
        kind: TokenKind::RParen,
        ..loc
    });
    Ok((lowered, close + 1))
}

fn result_helpers(args: &[Vec<Token>], specialized: &str) -> Vec<Token> {
    let loc = &args[0][0];
    let make = |kind| Token {
        kind,
        ..loc.clone()
    };
    let mut result = Vec::new();
    for (ok, ty) in [(true, &args[0]), (false, &args[1])] {
        result.extend([
            make(TokenKind::Ident("function".into())),
            make(TokenKind::Ident(format!(
                "__phc_{}_{}",
                if ok { "ok" } else { "err" },
                specialized
            ))),
            make(TokenKind::LParen),
        ]);
        result.extend(ty.iter().cloned());
        result.extend([
            make(TokenKind::Variable("payload".into())),
            make(TokenKind::RParen),
            make(TokenKind::Colon),
            make(TokenKind::Ident(specialized.into())),
            make(TokenKind::LBrace),
            make(TokenKind::Ident("return".into())),
            make(TokenKind::Ident("new".into())),
            make(TokenKind::Ident(specialized.into())),
            make(TokenKind::LParen),
            make(TokenKind::Ident(ok.to_string())),
            make(TokenKind::Comma),
        ]);
        if ok {
            result.push(make(TokenKind::Variable("payload".into())));
        } else {
            result.push(make(TokenKind::Ident("null".into())));
        }
        result.push(make(TokenKind::Comma));
        if ok {
            result.push(make(TokenKind::Ident("null".into())));
        } else {
            result.push(make(TokenKind::Variable("payload".into())));
        }
        result.extend([
            make(TokenKind::RParen),
            make(TokenKind::Semicolon),
            make(TokenKind::RBrace),
        ]);
    }
    result
}

fn matching_paren(tokens: &[Token], open: usize) -> Result<usize, String> {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
    }
    Err(at(tokens, open, "unterminated ok/err call"))
}

fn split_call_args(
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Result<Vec<(usize, usize)>, String> {
    if start == end {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    let mut segment = start;
    let mut parens = 0;
    let mut brackets = 0;
    let mut braces = 0;
    let mut angles = 0;
    for (i, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens -= 1,
            TokenKind::LBracket => brackets += 1,
            TokenKind::RBracket => brackets -= 1,
            TokenKind::LBrace => braces += 1,
            TokenKind::RBrace => braces -= 1,
            TokenKind::Less
                if i > start
                    && matches!(tokens[i - 1].kind, TokenKind::Ident(_))
                    && angle_args(tokens, i).is_ok() =>
            {
                angles += 1
            }
            TokenKind::Greater if angles > 0 => angles -= 1,
            TokenKind::Comma if parens == 0 && brackets == 0 && braces == 0 && angles == 0 => {
                result.push((segment, i));
                segment = i + 1;
            }
            _ => {}
        }
    }
    result.push((segment, end));
    Ok(result)
}

fn substitute(tokens: &[Token], map: &HashMap<String, Vec<Token>>) -> Vec<Token> {
    let mut result = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if let TokenKind::Ident(name) = &token.kind
            && let Some(replacement) = map.get(name)
            && !index.checked_sub(1).is_some_and(|i| {
                matches!(tokens[i].kind, TokenKind::Arrow)
                    || (matches!(tokens[i].kind, TokenKind::Colon)
                        && i > 0
                        && matches!(tokens[i - 1].kind, TokenKind::Colon))
            })
            && (matches!(
                tokens.get(index + 1).map(|t| &t.kind),
                Some(TokenKind::Variable(_) | TokenKind::Colon)
            ) || index.checked_sub(1).is_some_and(|i| {
                matches!(tokens[i].kind, TokenKind::Question | TokenKind::Colon)
                    || matches!(tokens[i].kind, TokenKind::Less | TokenKind::Comma) && within_type_arguments(tokens, index)
                    || matches!(&tokens[i].kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("new"))
            }))
        {
            result.extend(replacement.clone());
            continue;
        }
        result.push(token.clone());
    }
    result
}

fn within_type_arguments(tokens: &[Token], index: usize) -> bool {
    (0..index).rev().any(|open| {
        matches!(tokens[open].kind, TokenKind::Less)
            && open > 0
            && matches!(tokens[open - 1].kind, TokenKind::Ident(_))
            && angle_args(tokens, open).is_ok_and(|(args, end)| {
                end > index && args.iter().all(|arg| validate_type_argument(arg).is_ok())
            })
    })
}

fn strip_decl_generic_args(tokens: &mut Vec<Token>) -> Result<(), String> {
    let Some(kind) = tokens.first().and_then(|t| match &t.kind {
        TokenKind::Ident(kind) => Some(kind),
        _ => None,
    }) else {
        return Ok(());
    };
    if !kind.eq_ignore_ascii_case("function") && !kind.eq_ignore_ascii_case("class") {
        return Ok(());
    }
    if !matches!(tokens.get(2).map(|t| &t.kind), Some(TokenKind::Less)) {
        return Ok(());
    }
    let (_, after) = angle_args(tokens, 2)?;
    tokens.drain(2..after);
    Ok(())
}

fn canonical_args(args: &[Vec<Token>]) -> String {
    args.iter()
        .map(|arg| {
            arg.iter()
                .map(|token| match &token.kind {
                    TokenKind::Ident(name) => format!("Ident({:?})", name.to_ascii_lowercase()),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn replace_decl_name(tokens: &mut [Token], old: &str, new: &str) {
    for token in tokens {
        if matches!(&token.kind, TokenKind::Ident(name) if name == old) {
            token.kind = TokenKind::Ident(new.to_string());
            break;
        }
    }
}

fn specialized_name(name: &str, args: &[Vec<Token>]) -> String {
    format!(
        "{}__{}",
        name,
        args.iter()
            .map(|arg| type_name(arg))
            .collect::<Vec<_>>()
            .join("__")
    )
}

fn type_name(tokens: &[Token]) -> String {
    let mut s = String::new();
    for token in tokens {
        match &token.kind {
            TokenKind::Ident(v) => s.push_str(&v.to_ascii_lowercase()),
            TokenKind::Variable(v) | TokenKind::String(v) => s.push_str(v),
            TokenKind::Question => s.push_str("nullable"),
            TokenKind::Less => s.push_str("__"),
            TokenKind::Greater => {}
            TokenKind::Comma => s.push_str("__"),
            _ => {}
        }
    }
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn angle_args(tokens: &[Token], less: usize) -> Result<(Vec<Vec<Token>>, usize), String> {
    let mut depth = 0;
    let mut current = Vec::new();
    let mut args = Vec::new();
    for i in less..tokens.len() {
        match tokens[i].kind {
            TokenKind::Less => {
                depth += 1;
                if depth > 1 {
                    current.push(tokens[i].clone());
                }
            }
            TokenKind::Greater => {
                depth -= 1;
                if depth == 0 {
                    if !current.is_empty() {
                        args.push(current);
                    }
                    return Ok((args, i + 1));
                }
                current.push(tokens[i].clone());
            }
            TokenKind::Comma if depth == 1 => {
                if current.is_empty() {
                    return Err(at(tokens, i, "empty generic type argument"));
                }
                args.push(std::mem::take(&mut current));
            }
            _ => current.push(tokens[i].clone()),
        }
    }
    Err(at(tokens, less, "unterminated generic argument list"))
}

fn block_end(tokens: &[Token], open: usize, what: &str) -> Result<usize, String> {
    if !matches!(tokens.get(open).map(|t| &t.kind), Some(TokenKind::LBrace)) {
        return Err(at(tokens, open, &format!("expected '{{' for {what}")));
    }
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i + 1);
                }
            }
            _ => {}
        }
    }
    Err(at(tokens, open, &format!("unterminated {what}")))
}

fn declaration_end(tokens: &[Token], start: usize) -> Result<usize, String> {
    let brace = find_token(tokens, start, TokenDiscriminant::LBrace)
        .ok_or_else(|| at(tokens, start, "expected generic declaration body"))?;
    block_end(tokens, brace, "generic declaration")
}

fn find_token(tokens: &[Token], start: usize, wanted: TokenDiscriminant) -> Option<usize> {
    match wanted {
        TokenDiscriminant::LBrace => tokens
            .iter()
            .enumerate()
            .skip(start)
            .find_map(|(i, t)| matches!(t.kind, TokenKind::LBrace).then_some(i)),
    }
}

#[derive(PartialEq, Eq)]
enum TokenDiscriminant {
    LBrace,
}
fn at(tokens: &[Token], index: usize, message: &str) -> String {
    let token = tokens.get(index).or_else(|| tokens.last());
    match token {
        Some(t) => format!("{}:{}: {message}", t.line, t.column),
        None => message.to_string(),
    }
}

fn builtin_result() -> Generic {
    let t = |kind| Token {
        kind,
        line: 1,
        column: 1,
    };
    Generic {
        name: "Result".into(),
        params: vec!["T".into(), "E".into()],
        kind: GenericKind::Class,
        context: Vec::new(),
        tokens: vec![
            t(TokenKind::Ident("class".into())),
            t(TokenKind::Ident("Result".into())),
            t(TokenKind::Less),
            t(TokenKind::Ident("T".into())),
            t(TokenKind::Comma),
            t(TokenKind::Ident("E".into())),
            t(TokenKind::Greater),
            t(TokenKind::LBrace),
            t(TokenKind::Ident("function".into())),
            t(TokenKind::Ident("__construct".into())),
            t(TokenKind::LParen),
            t(TokenKind::Ident("public".into())),
            t(TokenKind::Ident("readonly".into())),
            t(TokenKind::Ident("bool".into())),
            t(TokenKind::Variable("ok".into())),
            t(TokenKind::Comma),
            t(TokenKind::Ident("public".into())),
            t(TokenKind::Ident("readonly".into())),
            t(TokenKind::Question),
            t(TokenKind::Ident("T".into())),
            t(TokenKind::Variable("value".into())),
            t(TokenKind::Comma),
            t(TokenKind::Ident("public".into())),
            t(TokenKind::Ident("readonly".into())),
            t(TokenKind::Question),
            t(TokenKind::Ident("E".into())),
            t(TokenKind::Variable("error".into())),
            t(TokenKind::RParen),
            t(TokenKind::LBrace),
            t(TokenKind::RBrace),
            t(TokenKind::RBrace),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;

    fn expand_php(source: &str) -> Vec<TokenKind> {
        expand(Lexer::new(source).tokenize().unwrap())
            .unwrap()
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn expands_function_and_nested_array() {
        let tokens = expand_php(
            "<?php function id<T>(T $x): T { return $x; } $x = id<int>(1); $items = id<array<int>>($input);",
        );
        assert!(tokens.windows(2).any(|w| matches!(
            (&w[0], &w[1]),
            (TokenKind::Ident(k), TokenKind::Ident(n)) if k == "function" && n == "id__int"
        )));
        assert!(tokens.windows(2).any(|w| matches!(
            (&w[0], &w[1]),
            (TokenKind::Ident(k), TokenKind::Ident(n)) if k == "function" && n == "id__array__int"
        )));
    }

    #[test]
    fn expands_class_type_and_constructor() {
        let tokens =
            expand_php("<?php class Box<T> { public T $value; } $x = new Box<array<int>>();");
        assert!(tokens.windows(2).any(|w| matches!(
            (&w[0], &w[1]),
            (TokenKind::Ident(k), TokenKind::Ident(n)) if k == "class" && n == "Box__array__int"
        )));
        assert!(tokens.windows(6).any(|w| matches!(
            w,
            [
                TokenKind::Ident(public),
                TokenKind::Ident(array),
                TokenKind::Less,
                TokenKind::Ident(int),
                TokenKind::Greater,
                TokenKind::Variable(value),
            ] if public == "public" && array == "array" && int == "int" && value == "value"
        )));
    }

    #[test]
    fn supplies_builtin_result_specialization() {
        let tokens = expand_php(
            "<?php function id<T>(T $x): T { return $x; } $result = ok<int, string>(id<int>(1)); $error = err<int, string>('bad');",
        );
        assert!(tokens.windows(2).any(|w| matches!(
            (&w[0], &w[1]),
            (TokenKind::Ident(k), TokenKind::Ident(n)) if k == "class" && n == "Result__int__string"
        )));
        assert!(tokens.windows(2).any(|w| matches!(
            (&w[0], &w[1]),
            (TokenKind::Ident(k), TokenKind::Ident(n)) if k == "function" && n == "id__int"
        )));
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t, TokenKind::Ident(n) if n == "new"))
        );
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t, TokenKind::Ident(n) if n == "readonly"))
        );
        assert!(tokens.windows(4).any(|w| matches!(
            w,
            [
                TokenKind::Ident(public),
                TokenKind::Ident(readonly),
                TokenKind::Ident(bool_type),
                TokenKind::Variable(ok),
            ] if public == "public" && readonly == "readonly" && bool_type == "bool" && ok == "ok"
        )));
        assert!(tokens.windows(5).any(|w| matches!(
            w,
            [
                TokenKind::Ident(public),
                TokenKind::Ident(readonly),
                TokenKind::Question,
                TokenKind::Ident(int_type),
                TokenKind::Variable(value),
            ] if public == "public" && readonly == "readonly" && int_type == "int" && value == "value"
        )));
        assert!(tokens.windows(5).any(|w| matches!(
            w,
            [
                TokenKind::Ident(public),
                TokenKind::Ident(readonly),
                TokenKind::Question,
                TokenKind::Ident(string_type),
                TokenKind::Variable(error),
            ] if public == "public" && readonly == "readonly" && string_type == "string" && error == "error"
        )));
        assert!(
            !tokens
                .iter()
                .any(|t| matches!(t, TokenKind::Ident(n) if n == "ok" || n == "err"))
        );
    }

    #[test]
    fn ordinary_less_than_is_preserved() {
        let tokens = expand_php(
            "<?php function id<T>(T $x): T { return $x; } $less = id < 2; $also_less = $left < $right;",
        );
        assert!(
            tokens
                .iter()
                .filter(|t| matches!(t, TokenKind::Less))
                .count()
                >= 2
        );
    }

    #[test]
    fn limits_expanding_recursive_specializations() {
        let source =
            "<?php function recur<T>(T $x): T { return recur<array<T>>($x); } $x = recur<int>(1);";
        assert!(
            expand(Lexer::new(source).tokenize().unwrap())
                .unwrap_err()
                .contains("specialization limit")
        );
    }

    #[test]
    fn rejects_specialization_name_collisions() {
        let source = "<?php function id<T>(T $x): T { return $x; } id<A__B>(1); id<A<B>>(2);";
        assert!(
            expand(Lexer::new(source).tokenize().unwrap())
                .unwrap_err()
                .contains("name collision")
        );
    }
}
