use crate::ast::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
#[derive(Clone)]
pub(crate) struct FunctionSig {
    pub(crate) params: Vec<Type>,
    pub(crate) return_type: Type,
    id: usize,
}

#[derive(Clone)]
pub(crate) struct FieldInfo {
    pub(crate) readonly: bool,
    pub(crate) ty: Type,
    pub(crate) offset: usize,
}

pub(crate) struct ClassInfo {
    pub(crate) fields: BTreeMap<String, FieldInfo>,
    pub(crate) field_count: usize,
}

pub(crate) struct CheckedProgram<'a> {
    pub(crate) program: &'a Program,
    pub(crate) function_locals: Vec<BTreeMap<String, Type>>,
    pub(crate) classes: HashMap<String, ClassInfo>,
    pub(crate) main_locals: BTreeMap<String, Type>,
}

#[derive(Clone, Default)]
struct FlowState {
    variables: BTreeMap<String, Type>,
    initialized_fields: BTreeSet<String>,
}

#[derive(Default)]
struct FlowResult {
    normal: Option<FlowState>,
    breaks: Vec<FlowState>,
    continues: Vec<FlowState>,
}

struct ConstructorInfo<'a> {
    class_name: &'a str,
    class: &'a ClassInfo,
}

#[derive(Clone, Copy)]
struct ConstructorContext<'a> {
    info: &'a ConstructorInfo<'a>,
    initialized_fields: &'a BTreeSet<String>,
}

pub(crate) fn canonical(name: &str) -> String {
    name.to_ascii_lowercase()
}

pub(crate) fn method_key(class: &str, method: &str) -> String {
    format!("{}::{}", canonical(class), canonical(method))
}

pub(crate) fn function_key(function: &Function) -> String {
    match &function.owner_class {
        Some(class) => method_key(class, &function.name),
        None => canonical(&function.name),
    }
}

fn type_error(line: usize, column: usize, message: impl AsRef<str>) -> String {
    format!("{line}:{column}: {}", message.as_ref())
}

pub(crate) fn check_program(program: &Program) -> Result<CheckedProgram<'_>, String> {
    let mut classes = HashMap::new();
    for class in &program.classes {
        let key = canonical(&class.name);
        if classes.contains_key(&key) {
            return Err(type_error(
                class.line,
                class.column,
                format!("class '{}' is already declared", class.name),
            ));
        }
        let mut fields = BTreeMap::new();
        for (index, field) in class.fields.iter().enumerate() {
            if fields.contains_key(&field.name) {
                return Err(type_error(
                    field.line,
                    field.column,
                    format!("property '${}' is declared more than once", field.name),
                ));
            }
            fields.insert(
                field.name.clone(),
                FieldInfo {
                    readonly: field.readonly,
                    ty: field.ty.clone(),
                    offset: index * 8,
                },
            );
        }
        classes.insert(
            key,
            ClassInfo {
                fields,
                field_count: class.fields.len(),
            },
        );
    }

    let mut done = BTreeSet::new();
    for class in &program.classes {
        for field in &class.fields {
            validate_type(&field.ty, field.line, field.column, &classes)?;
        }
        check_acyclic(&class.name, &classes, &mut BTreeSet::new(), &mut done)
            .map_err(|e| type_error(class.line, class.column, e))?;
    }
    let mut signatures = HashMap::new();
    for (index, function) in program.functions.iter().enumerate() {
        let key = function_key(function);
        if signatures.contains_key(&key) {
            return Err(type_error(
                function.line,
                function.column,
                format!("function or method '{}' is already declared", function.name),
            ));
        }
        if let Some(owner) = &function.owner_class
            && !classes.contains_key(&canonical(owner))
        {
            return Err(type_error(
                function.line,
                function.column,
                format!("unknown class '{owner}'"),
            ));
        }
        for (_, ty) in &function.params {
            validate_type(ty, function.line, function.column, &classes)?;
        }
        validate_type(
            &function.return_type,
            function.line,
            function.column,
            &classes,
        )?;
        let mut names = BTreeSet::new();
        if function.owner_class.is_some() {
            names.insert("this".to_string());
        }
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
                params: function.params.iter().map(|(_, ty)| ty.clone()).collect(),
                return_type: function.return_type.clone(),
                id: index,
            },
        );
    }

    for class in &program.classes {
        if !class.fields.is_empty()
            && !signatures.contains_key(&method_key(&class.name, "__construct"))
        {
            return Err(type_error(
                class.line,
                class.column,
                format!(
                    "class '{}' has properties but no constructor to initialize them",
                    class.name
                ),
            ));
        }
    }

    let mut function_locals = Vec::with_capacity(program.functions.len());
    for function in &program.functions {
        let mut locals = BTreeMap::new();
        if let Some(owner) = &function.owner_class {
            locals.insert("this".to_string(), Type::Class(owner.clone()));
        }
        for (name, ty) in &function.params {
            locals.insert(name.clone(), ty.clone());
        }
        let is_constructor = function
            .owner_class
            .as_deref()
            .is_some_and(|_| function.name.eq_ignore_ascii_case("__construct"));
        let constructor_info = if is_constructor {
            let owner = function.owner_class.as_deref().unwrap();
            Some(ConstructorInfo {
                class_name: owner,
                class: classes.get(&canonical(owner)).unwrap(),
            })
        } else {
            None
        };
        let flow = check_statements(
            &function.body,
            FlowState {
                variables: locals.clone(),
                initialized_fields: constructor_info
                    .iter()
                    .flat_map(|c| c.class.fields.iter())
                    .filter(|(_, f)| f.readonly)
                    .map(|(name, _)| name.clone())
                    .collect(),
            },
            &mut locals,
            Scope {
                return_type: Some(&function.return_type),
                signatures: &signatures,
                classes: &classes,
                constructor: constructor_info.as_ref(),
            },
            0,
        )?;
        if function.return_type != Type::Void && flow.normal.is_some() {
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
        if let Some(constructor) = &constructor_info {
            let exits = flow.normal.iter().chain(flow.breaks.iter());
            for exit in exits {
                ensure_constructor_initialized(exit, constructor, function.line, function.column)?;
            }
        }
        function_locals.push(locals);
    }

    let mut main_locals = BTreeMap::new();
    check_statements(
        &program.statements,
        FlowState::default(),
        &mut main_locals,
        Scope {
            return_type: None,
            signatures: &signatures,
            classes: &classes,
            constructor: None,
        },
        0,
    )?;

    Ok(CheckedProgram {
        program,
        function_locals,
        classes,
        main_locals,
    })
}

// Reference counting needs an acyclic ownership graph, including containers.
fn check_acyclic(
    name: &str,
    classes: &HashMap<String, ClassInfo>,
    path: &mut BTreeSet<String>,
    done: &mut BTreeSet<String>,
) -> Result<(), String> {
    if done.contains(name) {
        return Ok(());
    }
    if !path.insert(name.to_owned()) {
        return Err(format!("cyclic ownership through class {name}"));
    }
    if let Some(class) = classes.get(name) {
        for field in class.fields.values() {
            let mut ty = &field.ty;
            while let Type::Nullable(t) | Type::Array(t) | Type::Map(t) = ty {
                ty = t;
            }
            match ty {
                Type::Class(child) | Type::Interface(_, child, _) => {
                    check_acyclic(child, classes, path, done)?
                }
                _ => {}
            }
        }
    }
    path.remove(name);
    done.insert(name.into());
    Ok(())
}
fn validate_type(
    ty: &Type,
    line: usize,
    column: usize,
    classes: &HashMap<String, ClassInfo>,
) -> Result<(), String> {
    if let Type::Nullable(t) = ty {
        return validate_type(t, line, column, classes);
    }
    if let Type::Array(t) | Type::Map(t) = ty {
        return validate_type(t, line, column, classes);
    }
    if let Type::Class(name) = ty
        && !classes.contains_key(&canonical(name))
    {
        return Err(type_error(
            line,
            column,
            format!("unknown class type '{name}'"),
        ));
    }
    Ok(())
}

fn accepts(got: &Type, expected: &Type) -> bool {
    got == expected
        || matches!((got, expected), (Type::Class(class), Type::Interface(_, implementation, _)) if canonical(class) == canonical(implementation))
        || matches!(expected, Type::Nullable(inner) if *got == Type::Null || accepts(got, inner))
}

fn common_type(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        Some(left.clone())
    } else if accepts(left, right) {
        Some(right.clone())
    } else if accepts(right, left) {
        Some(left.clone())
    } else if *left == Type::Null && *right != Type::Void {
        Some(Type::Nullable(Box::new(right.clone())))
    } else if *right == Type::Null && *left != Type::Void {
        Some(Type::Nullable(Box::new(left.clone())))
    } else {
        None
    }
}

fn merge_states(states: impl IntoIterator<Item = FlowState>) -> Option<FlowState> {
    let mut states = states.into_iter();
    let mut merged = states.next()?;
    for state in states {
        merged
            .variables
            .retain(|name, ty| state.variables.get(name) == Some(ty));
        merged
            .initialized_fields
            .retain(|name| state.initialized_fields.contains(name));
    }
    Some(merged)
}

fn constructor_context<'a>(
    state: &'a FlowState,
    constructor: Option<&'a ConstructorInfo<'a>>,
) -> Option<ConstructorContext<'a>> {
    constructor.map(|info| ConstructorContext {
        info,
        initialized_fields: &state.initialized_fields,
    })
}

fn ensure_constructor_initialized(
    state: &FlowState,
    constructor: &ConstructorInfo<'_>,
    line: usize,
    column: usize,
) -> Result<(), String> {
    if let Some(field) = constructor
        .class
        .fields
        .keys()
        .find(|field| !state.initialized_fields.contains(*field))
    {
        return Err(type_error(
            line,
            column,
            format!("constructor exits before initializing property '${field}'"),
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Scope<'a> {
    return_type: Option<&'a Type>,
    signatures: &'a HashMap<String, FunctionSig>,
    classes: &'a HashMap<String, ClassInfo>,
    constructor: Option<&'a ConstructorInfo<'a>>,
}

fn check_statements(
    statements: &[Stmt],
    initial: FlowState,
    all_locals: &mut BTreeMap<String, Type>,
    scope: Scope<'_>,
    loop_depth: usize,
) -> Result<FlowResult, String> {
    let mut flow = FlowResult {
        normal: Some(initial.clone()),
        ..FlowResult::default()
    };
    let mut diagnostic_state = initial;

    for statement in statements {
        let input = match flow.normal.take() {
            Some(state) => Some((true, state)),
            None => Some((false, diagnostic_state.clone())),
        };
        let (reachable, input) = input.unwrap();
        let mut statement_flow = check_statement(statement, input, all_locals, scope, loop_depth)?;
        diagnostic_state = statement_flow.normal.clone().unwrap_or(diagnostic_state);
        if reachable {
            flow.normal = statement_flow.normal.take();
            flow.breaks.append(&mut statement_flow.breaks);
            flow.continues.append(&mut statement_flow.continues);
        }
    }
    Ok(flow)
}

fn check_statement(
    statement: &Stmt,
    mut state: FlowState,
    all_locals: &mut BTreeMap<String, Type>,
    scope: Scope<'_>,
    loop_depth: usize,
) -> Result<FlowResult, String> {
    let Scope {
        return_type,
        signatures,
        classes,
        constructor,
    } = scope;
    let mut flow = FlowResult::default();
    let ty = |expression: &Expr, state: &FlowState| {
        type_expression_in_state(expression, state, signatures, classes, constructor)
    };
    match &statement.kind {
        StmtKind::Assign(name, expression) => {
            if name == "this" {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    "cannot assign to $this",
                ));
            }
            let expected = all_locals.get(name);
            let value_type = type_expression_with_context(
                expression,
                &state.variables,
                signatures,
                classes,
                constructor_context(&state, constructor),
                expected,
            )?;
            if value_type == Type::Void {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    "cannot assign the result of a void function",
                ));
            }
            if let Some(previous) = all_locals.get(name) {
                if !accepts(&value_type, previous) {
                    return Err(type_error(
                        statement.line,
                        statement.column,
                        format!(
                            "cannot assign {} to '${name}', whose type is {}",
                            value_type.name(),
                            previous.name()
                        ),
                    ));
                }
            } else {
                all_locals.insert(name.clone(), value_type.clone());
            }
            state.variables.insert(name.clone(), value_type);
        }
        StmtKind::IndexAssign(name, index, value) => {
            let Some(array_type) = state.variables.get(name).cloned() else {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    format!("array '${name}' is used before assignment"),
                ));
            };
            let Some(element_type) = array_type.array_element() else {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    format!(
                        "'${name}' has type {}, expected an array",
                        array_type.name()
                    ),
                ));
            };
            let key_type = if matches!(array_type, Type::Map(_)) {
                Type::String
            } else {
                Type::Int
            };
            if index.is_none() && key_type == Type::String {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    "map assignment requires a string key",
                ));
            }
            if let Some(index) = index {
                let index_type = ty(index, &state)?;
                if index_type != key_type {
                    return Err(type_error(
                        index.line,
                        index.column,
                        format!(
                            "index has type {}, expected {}",
                            index_type.name(),
                            key_type.name()
                        ),
                    ));
                }
            }
            let value_type = type_expression_with_context(
                value,
                &state.variables,
                signatures,
                classes,
                constructor_context(&state, constructor),
                Some(&element_type),
            )?;
            if !accepts(&value_type, &element_type) {
                return Err(type_error(
                    value.line,
                    value.column,
                    format!(
                        "array element has type {}, expected {}",
                        value_type.name(),
                        element_type.name()
                    ),
                ));
            }
        }
        StmtKind::PropertyAssign(object, property, value) => {
            let is_this = matches!(object.kind, ExprKind::Variable(ref name) if name == "this")
                && constructor.is_some();
            let object_type = if is_this {
                Type::Class(constructor.unwrap().class_name.to_string())
            } else {
                ty(object, &state)?
            };
            let Type::Class(class_name) = &object_type else {
                return Err(type_error(
                    object.line,
                    object.column,
                    format!(
                        "property access requires an object, got {}",
                        object_type.name()
                    ),
                ));
            };
            let Some(class) = classes.get(&canonical(class_name)) else {
                return Err(type_error(
                    object.line,
                    object.column,
                    format!("unknown class '{class_name}'"),
                ));
            };
            let Some(field) = class.fields.get(property) else {
                return Err(type_error(
                    object.line,
                    object.column,
                    format!("class '{class_name}' has no property '${property}'"),
                ));
            };
            if field.readonly {
                return Err(type_error(
                    object.line,
                    object.column,
                    format!("cannot assign readonly property '${property}'"),
                ));
            }
            let value_type = type_expression_with_context(
                value,
                &state.variables,
                signatures,
                classes,
                constructor_context(&state, constructor),
                Some(&field.ty),
            )?;
            if !accepts(&value_type, &field.ty) {
                return Err(type_error(
                    value.line,
                    value.column,
                    format!(
                        "property '${property}' has type {}, got {}",
                        field.ty.name(),
                        value_type.name()
                    ),
                ));
            }
            if is_this {
                state.initialized_fields.insert(property.clone());
            }
        }
        StmtKind::Echo(expressions) => {
            for expression in expressions {
                let expression_type = ty(expression, &state)?;
                if !matches!(expression_type, Type::Int | Type::Bool | Type::String) {
                    return Err(type_error(
                        expression.line,
                        expression.column,
                        format!("echo cannot print a {} value", expression_type.name()),
                    ));
                }
            }
        }
        StmtKind::Return(value) => {
            let Some(return_type) = return_type else {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    "return is only supported inside functions",
                ));
            };
            match value {
                None if *return_type == Type::Void => {}
                Some(_) if *return_type == Type::Void => {
                    return Err(type_error(
                        statement.line,
                        statement.column,
                        "void functions cannot return a value",
                    ));
                }
                None => {
                    return Err(type_error(
                        statement.line,
                        statement.column,
                        format!("expected a {} return value", return_type.name()),
                    ));
                }
                Some(expression) => {
                    let got = type_expression_with_context(
                        expression,
                        &state.variables,
                        signatures,
                        classes,
                        constructor_context(&state, constructor),
                        Some(return_type),
                    )?;
                    if !accepts(&got, return_type) {
                        return Err(type_error(
                            expression.line,
                            expression.column,
                            format!(
                                "return type is {}, expected {}",
                                got.name(),
                                return_type.name()
                            ),
                        ));
                    }
                }
            }
            if let Some(constructor) = constructor {
                ensure_constructor_initialized(
                    &state,
                    constructor,
                    statement.line,
                    statement.column,
                )?;
            }
            flow.normal = None;
        }
        StmtKind::If(condition, then_body, else_body) => {
            let got = ty(condition, &state)?;
            if got != Type::Bool {
                return Err(type_error(
                    condition.line,
                    condition.column,
                    format!("if condition has type {}, expected bool", got.name()),
                ));
            }
            let then_flow =
                check_statements(then_body, state.clone(), all_locals, scope, loop_depth)?;
            let else_flow =
                check_statements(else_body, state.clone(), all_locals, scope, loop_depth)?;
            flow.normal = merge_states(then_flow.normal.into_iter().chain(else_flow.normal));
            flow.breaks = then_flow.breaks;
            flow.breaks.extend(else_flow.breaks);
            flow.continues = then_flow.continues;
            flow.continues.extend(else_flow.continues);
        }
        StmtKind::While(condition, body) => {
            let got = ty(condition, &state)?;
            if got != Type::Bool {
                return Err(type_error(
                    condition.line,
                    condition.column,
                    format!("while condition has type {}, expected bool", got.name()),
                ));
            }
            let always_true = matches!(condition.kind, ExprKind::Bool(true));
            let body_flow =
                check_statements(body, state.clone(), all_locals, scope, loop_depth + 1)?;
            let mut loop_exits = body_flow.breaks;
            if !always_true {
                loop_exits.push(state.clone());
            }
            flow.normal = merge_states(loop_exits);
        }
        StmtKind::For(init, condition, step, body) => {
            let init_flow = check_statements(init, state.clone(), all_locals, scope, loop_depth)?;
            let Some(loop_state) = init_flow.normal else {
                flow.normal = None;
                return Ok(flow);
            };
            let got = ty(condition, &loop_state)?;
            if got != Type::Bool {
                return Err(type_error(
                    condition.line,
                    condition.column,
                    format!("for condition has type {}, expected bool", got.name()),
                ));
            }
            let body_flow =
                check_statements(body, loop_state.clone(), all_locals, scope, loop_depth + 1)?;
            let mut step_inputs = body_flow.continues;
            if let Some(normal) = body_flow.normal {
                step_inputs.push(normal);
            }
            let mut exits = body_flow.breaks;
            let input = merge_states(step_inputs).unwrap_or_else(|| loop_state.clone());
            check_statements(step, input, all_locals, scope, loop_depth + 1)?;
            if !matches!(condition.kind, ExprKind::Bool(true)) {
                exits.push(loop_state);
            }
            flow.normal = merge_states(exits);
        }
        StmtKind::Break if loop_depth == 0 => {
            return Err(type_error(
                statement.line,
                statement.column,
                "'break' is only valid inside a loop",
            ));
        }
        StmtKind::Continue if loop_depth == 0 => {
            return Err(type_error(
                statement.line,
                statement.column,
                "'continue' is only valid inside a loop",
            ));
        }
        StmtKind::Break => {
            flow.normal = None;
            flow.breaks.push(state.clone());
        }
        StmtKind::Continue => {
            flow.normal = None;
            flow.continues.push(state.clone());
        }
        StmtKind::Expr(expression) => {
            ty(expression, &state)?;
        }
    }
    if matches!(
        statement.kind,
        StmtKind::Assign(..)
            | StmtKind::IndexAssign(..)
            | StmtKind::PropertyAssign(..)
            | StmtKind::Echo(..)
            | StmtKind::Expr(..)
    ) {
        flow.normal = Some(state);
    }
    Ok(flow)
}

fn type_expression_in_state(
    expression: &Expr,
    state: &FlowState,
    signatures: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    constructor: Option<&ConstructorInfo<'_>>,
) -> Result<Type, String> {
    type_expression_with_context(
        expression,
        &state.variables,
        signatures,
        classes,
        constructor_context(state, constructor),
        None,
    )
}

pub(crate) fn check_constant_expression(expression: &Expr) -> Result<Type, String> {
    type_expression_with_context(
        expression,
        &BTreeMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        None,
        None,
    )
}

fn type_expression_with_context(
    expression: &Expr,
    available: &BTreeMap<String, Type>,
    signatures: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    constructor: Option<ConstructorContext<'_>>,
    expected: Option<&Type>,
) -> Result<Type, String> {
    let context = match expected {
        Some(Type::Nullable(t))
            if matches!(expression.kind, ExprKind::Array(_) | ExprKind::Map(_)) =>
        {
            Some(t.as_ref())
        }
        _ => expected,
    };
    let inferred = infer(
        expression,
        available,
        signatures,
        classes,
        constructor,
        context,
    )?;
    let ty = match expected {
        Some(t) if accepts(&inferred, t) => t.clone(),
        _ => inferred,
    };
    expression.ty.get_or_init(|| ty.clone());
    Ok(ty)
}

fn infer(
    expression: &Expr,
    available: &BTreeMap<String, Type>,
    signatures: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    constructor: Option<ConstructorContext<'_>>,
    expected: Option<&Type>,
) -> Result<Type, String> {
    let fail = |message: String| Err(type_error(expression.line, expression.column, message));
    let recurse = |child: &Expr| {
        type_expression_with_context(child, available, signatures, classes, constructor, None)
    };
    let check_args = |name: &str, args: &[Expr], sig: &FunctionSig| -> Result<(), String> {
        if args.len() != sig.params.len() {
            return Err(type_error(
                expression.line,
                expression.column,
                format!(
                    "{name} expects {} argument(s), got {}",
                    sig.params.len(),
                    args.len()
                ),
            ));
        }
        for (i, (arg, want)) in args.iter().zip(&sig.params).enumerate() {
            let got = type_expression_with_context(
                arg,
                available,
                signatures,
                classes,
                constructor,
                Some(want),
            )?;
            if !accepts(&got, want) {
                return Err(type_error(
                    arg.line,
                    arg.column,
                    format!(
                        "argument {} to {name} has type {}, expected {}",
                        i + 1,
                        got.name(),
                        want.name()
                    ),
                ));
            }
        }
        expression.callee.get_or_init(|| sig.id);
        Ok(())
    };
    match &expression.kind {
        ExprKind::Generic(..) => fail("unspecialized expression".into()),
        ExprKind::Integer(_) => Ok(Type::Int),
        ExprKind::Bool(_) => Ok(Type::Bool),
        ExprKind::Null => Ok(Type::Null),
        ExprKind::Constant(_) => fail("unresolved constant".into()),
        ExprKind::String(value) => {
            if value.contains('\0') {
                fail("string literals cannot contain NUL bytes".into())
            } else {
                Ok(Type::String)
            }
        }
        ExprKind::Interpolated(parts) => {
            for part in parts {
                if let StringPart::Text(text) = part
                    && text.contains('\0')
                {
                    return fail("string literals cannot contain NUL bytes".into());
                }
                if let StringPart::Variable(name) = part {
                    let Some(ty) = available.get(name) else {
                        return fail(format!("variable '${name}' is used before assignment"));
                    };
                    if !matches!(ty, Type::Int | Type::Bool | Type::String) {
                        return fail(format!("cannot interpolate a {} value", ty.name()));
                    }
                }
            }
            Ok(Type::String)
        }
        ExprKind::New(class_name, args) => {
            let Some(_) = classes.get(&canonical(class_name)) else {
                return fail(format!("unknown class '{class_name}'"));
            };
            let constructor = signatures.get(&method_key(class_name, "__construct"));
            if let Some(constructor) = constructor {
                check_args(&format!("{class_name}::__construct"), args, constructor)?;
            } else if !args.is_empty() {
                return fail(format!(
                    "class '{class_name}' has no constructor and accepts no arguments"
                ));
            }
            Ok(Type::Class(class_name.clone()))
        }
        ExprKind::Property(object, property) => {
            let direct_this = matches!(object.kind, ExprKind::Variable(ref name) if name == "this");
            let object_type = if direct_this {
                if let Some(constructor) = constructor {
                    Type::Class(constructor.info.class_name.to_string())
                } else {
                    recurse(object)?
                }
            } else {
                recurse(object)?
            };
            let Type::Class(class_name) = &object_type else {
                return fail(format!(
                    "property access requires an object, got {}",
                    object_type.name()
                ));
            };
            let Some(class) = classes.get(&canonical(class_name)) else {
                return fail(format!("unknown class '{class_name}'"));
            };
            let Some(field) = class.fields.get(property) else {
                return fail(format!(
                    "class '{class_name}' has no property '${property}'"
                ));
            };
            if direct_this
                && let Some(constructor) = constructor
                && !constructor.initialized_fields.contains(property)
            {
                return fail(format!(
                    "property '${property}' is read before initialization"
                ));
            }
            Ok(field.ty.clone())
        }
        ExprKind::MethodCall(object, method, args) => {
            if method.eq_ignore_ascii_case("__construct") {
                return fail("constructors can only be called through new".into());
            }
            let direct_this = matches!(object.kind, ExprKind::Variable(ref name) if name == "this");
            let object_type = if direct_this {
                if let Some(constructor) = constructor {
                    if let Some(field) = constructor
                        .info
                        .class
                        .fields
                        .keys()
                        .find(|field| !constructor.initialized_fields.contains(*field))
                    {
                        return fail(format!(
                            "$this escapes before initializing property '${field}'"
                        ));
                    }
                    Type::Class(constructor.info.class_name.to_string())
                } else {
                    recurse(object)?
                }
            } else {
                recurse(object)?
            };
            let class_name = match &object_type {
                Type::Class(name) => name,
                Type::Interface(name, class, methods) => {
                    if !methods
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(method))
                    {
                        return fail(format!("interface '{name}' has no method '{method}'"));
                    }
                    class
                }
                _ => {
                    return fail(format!(
                        "method call requires an object, got {}",
                        object_type.name()
                    ));
                }
            };
            let Some(signature) = signatures.get(&method_key(class_name, method)) else {
                return fail(format!("class '{class_name}' has no method '{method}'"));
            };
            check_args(&format!("{class_name}::{method}"), args, signature)?;
            Ok(signature.return_type.clone())
        }
        ExprKind::EnumCase(name, _) => Ok(Type::Enum(name.clone())),
        ExprKind::Map(entries) => {
            let mut element = match expected {
                Some(Type::Map(t)) => Some(*t.clone()),
                _ => None,
            };
            for (k, v) in entries {
                if recurse(k)? != Type::String {
                    return fail("map keys must be strings".into());
                }
                let ty = type_expression_with_context(
                    v,
                    available,
                    signatures,
                    classes,
                    constructor,
                    element.as_ref(),
                )?;
                if matches!(ty, Type::Void | Type::Null)
                    || element.as_ref().is_some_and(|t| *t != ty)
                {
                    return fail("map values must have one concrete type".into());
                }
                element = Some(ty);
            }
            Ok(Type::Map(Box::new(element.ok_or_else(|| {
                type_error(expression.line, expression.column, "map needs a value type")
            })?)))
        }
        ExprKind::Array(values) => {
            if values.is_empty()
                && let Some(Type::Map(t)) = expected
            {
                return Ok(Type::Map(t.clone()));
            }

            let Some(first) = values.first() else {
                if let Some(Type::Array(element)) = expected {
                    return Ok(Type::Array(element.clone()));
                }
                return fail("empty arrays need an explicit element type".into());
            };
            let contextual_element = match expected {
                Some(Type::Array(element)) => Some(element.as_ref()),
                _ => None,
            };
            let element_type = type_expression_with_context(
                first,
                available,
                signatures,
                classes,
                constructor,
                contextual_element,
            )?;
            if Type::array_of(&element_type).is_none() {
                return fail(format!(
                    "arrays cannot contain {} values",
                    element_type.name()
                ));
            }
            for value in &values[1..] {
                let got = type_expression_with_context(
                    value,
                    available,
                    signatures,
                    classes,
                    constructor,
                    Some(&element_type),
                )?;
                if !accepts(&got, &element_type) {
                    return Err(type_error(
                        value.line,
                        value.column,
                        format!(
                            "array element has type {}, expected {}",
                            got.name(),
                            element_type.name()
                        ),
                    ));
                }
            }
            Ok(Type::array_of(&element_type).unwrap())
        }
        ExprKind::Variable(name) => {
            if name == "this"
                && let Some(constructor) = constructor
                && let Some(field) = constructor
                    .info
                    .class
                    .fields
                    .keys()
                    .find(|field| !constructor.initialized_fields.contains(*field))
            {
                return fail(format!(
                    "$this escapes before initializing property '${field}'"
                ));
            }
            available.get(name).cloned().ok_or_else(|| {
                type_error(
                    expression.line,
                    expression.column,
                    format!("variable '${name}' is used before assignment"),
                )
            })
        }
        ExprKind::Count(value) => {
            if matches!(recurse(value)?, Type::Array(_) | Type::Map(_)) {
                Ok(Type::Int)
            } else {
                fail("count requires an array".into())
            }
        }
        ExprKind::Index(_, index) | ExprKind::Lookup(_, index) => {
            let container = match &expression.kind {
                ExprKind::Index(name, _) => available.get(name).cloned().ok_or_else(|| {
                    type_error(
                        expression.line,
                        expression.column,
                        format!("array '${name}' is used before assignment"),
                    )
                })?,
                ExprKind::Lookup(base, _) => recurse(base)?,
                _ => unreachable!(),
            };
            let Some(t) = container.array_element() else {
                return fail(format!("cannot index {}", container.name()));
            };
            let key = if matches!(container, Type::Map(_)) {
                Type::String
            } else {
                Type::Int
            };
            if recurse(index)? != key {
                return fail(format!("index requires {}", key.name()));
            }
            Ok(t)
        }
        ExprKind::Append(name) => fail(format!(
            "append target '${name}[]' is only valid on the left side of an assignment"
        )),
        ExprKind::Call(name, args) => {
            let Some(signature) = signatures.get(&canonical(name)) else {
                return fail(format!("unknown function '{name}'"));
            };
            check_args(name, args, signature)?;
            Ok(signature.return_type.clone())
        }
        ExprKind::Unary(operator, operand) => {
            let got = recurse(operand)?;
            match (operator, &got) {
                (UnaryOp::Negate, Type::Int) => Ok(Type::Int),
                (UnaryOp::Not, Type::Bool) => Ok(Type::Bool),
                (UnaryOp::Negate, _) => fail(format!("unary '-' requires int, got {}", got.name())),
                (UnaryOp::Not, _) => fail(format!("'!' requires bool, got {}", got.name())),
            }
        }
        ExprKind::Match(scrutinee, arms, default) => {
            let scrutinee_type = recurse(scrutinee)?;
            if scrutinee_type == Type::Void {
                return fail("match requires a value".into());
            }
            let mut result = None;
            for (patterns, value) in arms {
                for pattern in patterns {
                    let pattern_type = recurse(pattern)?;
                    if pattern_type == Type::Void {
                        return fail("void is not a match pattern".into());
                    }
                    if common_type(&scrutinee_type, &pattern_type).is_none()
                        && scrutinee_type != Type::Null
                        && pattern_type != Type::Null
                    {
                        return fail(format!(
                            "match pattern has type {}, expected {}",
                            pattern_type.name(),
                            scrutinee_type.name()
                        ));
                    }
                }
                let value_type = type_expression_with_context(
                    value,
                    available,
                    signatures,
                    classes,
                    constructor,
                    expected,
                )?;
                result = Some(match result {
                    None => value_type,
                    Some(previous) => common_type(&previous, &value_type).ok_or_else(|| {
                        type_error(
                            value.line,
                            value.column,
                            format!(
                                "match arm has type {}, expected {}",
                                value_type.name(),
                                previous.name()
                            ),
                        )
                    })?,
                });
            }
            let value_type = type_expression_with_context(
                default,
                available,
                signatures,
                classes,
                constructor,
                expected,
            )?;
            let Some(result) = result else {
                return Ok(value_type);
            };
            common_type(&result, &value_type).ok_or_else(|| {
                type_error(
                    default.line,
                    default.column,
                    format!(
                        "match default has type {}, expected {}",
                        value_type.name(),
                        result.name()
                    ),
                )
            })
        }
        ExprKind::Binary(left, operator, right) => {
            let left_type = recurse(left)?;
            let right_type = recurse(right)?;
            match operator {
                BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Modulo => {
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
                BinaryOp::Concat => {
                    if left_type == Type::String && right_type == Type::String {
                        Ok(Type::String)
                    } else {
                        fail(format!(
                            "concatenation requires two strings, got {} and {}",
                            left_type.name(),
                            right_type.name()
                        ))
                    }
                }
                BinaryOp::And | BinaryOp::Or => {
                    if left_type == Type::Bool && right_type == Type::Bool {
                        Ok(Type::Bool)
                    } else {
                        fail(format!(
                            "logical operation requires two bools, got {} and {}",
                            left_type.name(),
                            right_type.name()
                        ))
                    }
                }
                BinaryOp::Equal | BinaryOp::NotEqual => {
                    if left_type == Type::Void || right_type == Type::Void {
                        return fail("cannot compare void".into());
                    }
                    if common_type(&left_type, &right_type).is_some()
                        || left_type == Type::Null
                        || right_type == Type::Null
                    {
                        Ok(Type::Bool)
                    } else {
                        fail(format!(
                            "equality requires compatible types, got {} and {}",
                            left_type.name(),
                            right_type.name()
                        ))
                    }
                }
                BinaryOp::Coalesce => match left_type {
                    Type::Null if right_type != Type::Void => Ok(right_type),
                    Type::Nullable(inner) if accepts(&right_type, &inner) => Ok(*inner),
                    Type::Nullable(inner)
                        if right_type == Type::Null
                            || right_type == Type::Nullable(inner.clone()) =>
                    {
                        Ok(Type::Nullable(inner))
                    }
                    Type::Nullable(inner) => fail(format!(
                        "fallback must have type {}, got {}",
                        inner.name(),
                        right_type.name()
                    )),
                    _ => fail(format!(
                        "coalesce requires nullable left operand, got {}",
                        left_type.name()
                    )),
                },
                BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => {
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

#[cfg(test)]
mod tests {
    use super::check_program;
    use crate::{lexer::Lexer, parser::Parser};

    fn check(source: &str) -> Result<(), String> {
        let tokens = Lexer::new(source).tokenize()?;
        let program = Parser::new(tokens).parse_program()?;
        check_program(&program).map(|_| ())
    }

    #[test]
    fn return_exit_is_excluded_from_variable_merge() {
        check(
            "<?php function value(bool $ready): int {
                if ($ready) { return 1; } else { $result = 2; }
                return $result;
            }",
        )
        .unwrap();
    }

    #[test]
    fn break_exits_merge_only_definitely_assigned_variables() {
        check(
            "<?php function value(bool $ready): int {
                while (true) {
                    if ($ready) { $result = 1; break; }
                    else { $result = 2; break; }
                }
                return $result;
            }",
        )
        .unwrap();

        let error = check(
            "<?php function value(bool $ready): int {
                while (true) {
                    if ($ready) { $result = 1; break; }
                    else { break; }
                }
                return $result;
            }",
        )
        .unwrap_err();
        assert!(error.contains("used before assignment"), "{error}");
    }

    #[test]
    fn continue_is_not_treated_as_a_loop_exit() {
        check(
            "<?php function value(bool $ready): int {
                while (true) {
                    if ($ready) { $result = 1; break; }
                    else { continue; }
                }
                return $result;
            }",
        )
        .unwrap();
    }

    #[test]
    fn constructor_fields_must_be_initialized_on_every_exit() {
        check(
            "<?php class Ready {
                public int $value;
                public function __construct(bool $ready) {
                    if ($ready) { $this->value = 1; }
                    else { $this->value = 2; }
                }
            }",
        )
        .unwrap();

        let error = check(
            "<?php class MaybeReady {
                public int $value;
                public function __construct(bool $ready) {
                    if ($ready) { $this->value = 1; }
                }
            }",
        )
        .unwrap_err();
        assert!(
            error.contains("exits before initializing property '$value'"),
            "{error}"
        );

        let return_error = check(
            "<?php class ReturnedEarly {
                public int $value;
                public function __construct(bool $ready) {
                    if ($ready) { return; }
                    $this->value = 1;
                }
            }",
        )
        .unwrap_err();
        assert!(
            return_error.contains("exits before initializing property '$value'"),
            "{return_error}"
        );
    }

    #[test]
    fn constructor_fields_cannot_be_read_or_escape_before_initialization() {
        let read_error = check(
            "<?php class ReadEarly {
                public int $value;
                public function __construct() {
                    $copy = $this->value;
                    $this->value = 1;
                }
            }",
        )
        .unwrap_err();
        assert!(
            read_error.contains("property '$value' is read before initialization"),
            "{read_error}"
        );

        let escape_error = check(
            "<?php class EscapeEarly {
                public int $value;
                public function __construct() {
                    $this->observe();
                    $this->value = 1;
                }
                public function observe(): void {}
            }",
        )
        .unwrap_err();
        assert!(
            escape_error.contains("$this escapes before initializing property '$value'"),
            "{escape_error}"
        );
    }

    #[test]
    fn properties_without_constructor_are_rejected() {
        let error = check("<?php class MissingConstructor { public int $value; }").unwrap_err();
        assert!(error.contains("no constructor to initialize"), "{error}");
    }

    #[test]
    fn v02_contextual_arrays_nullable_and_operators() {
        check(
            "<?php
            function takes(?int $value, array<int> $items): ?int {
                return $value ?? $items[0];
            }
            function run(?int $value): ?int {
                $items = [1];
                $items[] = 1;
                for ($i = 0; $i < 2; $i++) {
                    $items[] = $i % 2;
                }
                $value = null;
                $value = takes($value, []);
                if (\"a\" == \"b\" && true || false) {
                    $value = $value ?? 1;
                }
                return match ($value) { null => 0, default => $value };
            }",
        )
        .unwrap();
    }

    #[test]
    fn nullable_properties_accept_null_and_scalar_values() {
        check(
            "<?php
            class Box {
                public ?int $value;
                public function __construct() {
                    $this->value = null;
                    $this->value = 1;
                }
            }",
        )
        .unwrap();
    }

    #[test]
    fn empty_array_requires_context() {
        let error = check("<?php $items = [];").unwrap_err();
        assert!(
            error.contains("empty arrays need an explicit element type"),
            "{error}"
        );
    }
}
