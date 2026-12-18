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
            if !matches!(field.ty, Type::Int | Type::Bool | Type::String) {
                return Err(type_error(
                    field.line,
                    field.column,
                    "class properties currently support int, bool, or string types",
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

fn validate_type(
    ty: &Type,
    line: usize,
    column: usize,
    classes: &HashMap<String, ClassInfo>,
) -> Result<(), String> {
    if let Type::Array(t) = ty {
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
        if reachable {
            diagnostic_state = statement_flow
                .normal
                .clone()
                .unwrap_or_else(|| diagnostic_state.clone());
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
            let value_type = ty(expression, &state)?;
            if value_type == Type::Void {
                return Err(type_error(
                    statement.line,
                    statement.column,
                    "cannot assign the result of a void function",
                ));
            }
            if let Some(previous) = all_locals.get(name) {
                if *previous != value_type {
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
            if let Some(index) = index {
                let index_type = ty(index, &state)?;
                if index_type != Type::Int {
                    return Err(type_error(
                        index.line,
                        index.column,
                        format!("array index has type {}, expected int", index_type.name()),
                    ));
                }
            }
            let value_type = ty(value, &state)?;
            if value_type != element_type {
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
            let value_type = ty(value, &state)?;
            if value_type != field.ty {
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
                    let got = ty(expression, &state)?;
                    if got != *return_type {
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
    )
}

fn type_expression_with_context(
    expression: &Expr,
    available: &BTreeMap<String, Type>,
    signatures: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    constructor: Option<ConstructorContext<'_>>,
) -> Result<Type, String> {
    let ty = infer(expression, available, signatures, classes, constructor)?;
    expression.ty.get_or_init(|| ty.clone());
    Ok(ty)
}

fn infer(
    expression: &Expr,
    available: &BTreeMap<String, Type>,
    signatures: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    constructor: Option<ConstructorContext<'_>>,
) -> Result<Type, String> {
    let fail = |message: String| Err(type_error(expression.line, expression.column, message));
    let recurse = |child: &Expr| {
        type_expression_with_context(child, available, signatures, classes, constructor)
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
            let got = recurse(arg)?;
            if got != *want {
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
        ExprKind::Integer(_) => Ok(Type::Int),
        ExprKind::Bool(_) => Ok(Type::Bool),
        ExprKind::String(value) => {
            if value.contains('\0') {
                fail("string literals cannot contain NUL bytes".into())
            } else {
                Ok(Type::String)
            }
        }
        ExprKind::Interpolated(parts) => {
            for part in parts {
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
            let Type::Class(class_name) = &object_type else {
                return fail(format!(
                    "method call requires an object, got {}",
                    object_type.name()
                ));
            };
            let Some(signature) = signatures.get(&method_key(class_name, method)) else {
                return fail(format!("class '{class_name}' has no method '{method}'"));
            };
            check_args(&format!("{class_name}::{method}"), args, signature)?;
            Ok(signature.return_type.clone())
        }
        ExprKind::Array(values) => {
            let Some(first) = values.first() else {
                return fail("empty arrays need an explicit element type".into());
            };
            let element_type = recurse(first)?;
            if Type::array_of(&element_type).is_none() {
                return fail(format!(
                    "arrays cannot contain {} values",
                    element_type.name()
                ));
            }
            for value in &values[1..] {
                let got = recurse(value)?;
                if got != element_type {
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
            if matches!(recurse(value)?, Type::Array(_)) {
                Ok(Type::Int)
            } else {
                fail("count requires an array".into())
            }
        }
        ExprKind::Index(name, index) => {
            let Some(array_type) = available.get(name).cloned() else {
                return fail(format!("array '${name}' is used before assignment"));
            };
            let Some(element_type) = array_type.array_element() else {
                return fail(format!(
                    "'${name}' has type {}, expected an array",
                    array_type.name()
                ));
            };
            let index_type = recurse(index)?;
            if index_type != Type::Int {
                return Err(type_error(
                    index.line,
                    index.column,
                    format!("array index has type {}, expected int", index_type.name()),
                ));
            }
            Ok(element_type)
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
        ExprKind::Binary(left, operator, right) => {
            let left_type = recurse(left)?;
            let right_type = recurse(right)?;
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
}
