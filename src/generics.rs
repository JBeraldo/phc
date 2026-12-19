//! Monomorphize parsed declarations before type checking. Names in the AST
//! already refer to their declaration or use site's namespace and imports.
use crate::ast::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const LIMIT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Function(String),
    Class(String),
    Result,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    target: Target,
    args: Vec<Type>,
}

struct Request {
    key: Key,
    name: String,
    line: usize,
    column: usize,
}

#[derive(Default)]
struct Specializer {
    functions: BTreeMap<String, Function>,
    classes: BTreeMap<String, (ClassDecl, Vec<Function>)>,
    known_types: BTreeSet<String>,
    results: BTreeSet<String>,
    instances: BTreeMap<Key, String>,
    pending: VecDeque<Request>,
    bindings: BTreeMap<String, Type>,
}

pub(crate) fn specialize(program: &mut Program) -> Result<(), String> {
    let mut pass = Specializer::default();
    pass.known_types.extend(program.enums.keys().cloned());
    pass.known_types
        .extend(program.interfaces.iter().map(|i| i.name.clone()));
    let mut class_names = BTreeSet::new();
    for class in std::mem::take(&mut program.classes) {
        if !class_names.insert(class.name.clone()) || pass.known_types.contains(&class.name) {
            return Err(format!(
                "{}:{}: duplicate type '{}'",
                class.line, class.column, class.name
            ));
        }
        if class.type_params.is_empty() {
            pass.known_types.insert(class.name.clone());
            program.classes.push(class);
        } else {
            pass.classes.insert(class.name.clone(), (class, Vec::new()));
        }
    }
    let mut names = BTreeSet::new();
    for function in std::mem::take(&mut program.functions) {
        let key = crate::check::function_key(&function);
        if !names.insert(key.clone()) {
            return Err(format!(
                "{}:{}: duplicate function or method '{}'",
                function.line, function.column, function.name
            ));
        }
        if let Some(owner) = &function.owner_class
            && let Some((_, methods)) = pass.classes.get_mut(owner)
        {
            methods.push(function);
        } else if function.type_params.is_empty() {
            program.functions.push(function);
        } else {
            pass.functions.insert(key, function);
        }
    }

    for class in &mut program.classes {
        pass.fields(class)?;
    }
    for interface in &mut program.interfaces {
        for method in &mut interface.methods {
            pass.function(method)?;
        }
    }
    for function in &mut program.functions {
        pass.function(function)?;
    }
    for (_, value) in &mut program.constants {
        pass.visit(value)?;
    }
    pass.block(&mut program.statements)?;

    while let Some(request) = pass.pending.pop_front() {
        let Request {
            key: Key { target, args },
            name,
            line,
            column,
        } = request;
        match target {
            Target::Function(base) => {
                let mut function = pass.functions[&base].clone();
                pass.bindings = std::mem::take(&mut function.type_params)
                    .into_iter()
                    .zip(args)
                    .collect();
                function.name = name;
                pass.function(&mut function)?;
                program.functions.push(function);
            }
            Target::Class(base) => {
                let (mut class, methods) = pass.classes[&base].clone();
                pass.bindings = std::mem::take(&mut class.type_params)
                    .into_iter()
                    .zip(args)
                    .collect();
                class.name = name.clone();
                pass.fields(&mut class)?;
                program.classes.push(class);
                for mut method in methods {
                    method.owner_class = Some(name.clone());
                    pass.function(&mut method)?;
                    program.functions.push(method);
                }
            }
            Target::Result => result_declarations(program, name, args, line, column),
        }
    }
    Ok(())
}

impl Specializer {
    fn fields(&mut self, class: &mut ClassDecl) -> Result<(), String> {
        for field in &mut class.fields {
            self.resolve(&mut field.ty, field.line, field.column)?;
        }
        Ok(())
    }

    fn function(&mut self, function: &mut Function) -> Result<(), String> {
        for (_, ty) in &mut function.params {
            self.resolve(ty, function.line, function.column)?;
        }
        self.resolve(&mut function.return_type, function.line, function.column)?;
        self.block(&mut function.body)
    }

    fn resolve(&mut self, ty: &mut Type, line: usize, column: usize) -> Result<(), String> {
        match ty {
            Type::Parameter(param) => {
                *ty = self
                    .bindings
                    .get(param)
                    .ok_or_else(|| format!("{line}:{column}: unbound type parameter '{param}'"))?
                    .clone();
            }
            Type::Applied(app) => {
                let (line, column) = (app.line, app.column);
                let target = match &app.base {
                    TypeConstructor::Class(name) => Target::Class(name.clone()),
                    TypeConstructor::Result => Target::Result,
                    TypeConstructor::Map => {
                        self.resolve(&mut app.args[0], line, column)?;
                        if app.args[0] != Type::String {
                            return Err(format!("{line}:{column}: map keys must have type string"));
                        }
                        let mut value = app.args.remove(1);
                        self.resolve(&mut value, line, column)?;
                        *ty = Type::Map(Box::new(value));
                        return Ok(());
                    }
                };
                *ty = Type::Class(self.request(
                    target,
                    std::mem::take(&mut app.args),
                    line,
                    column,
                )?);
            }
            Type::Array(inner) | Type::Map(inner) => self.resolve(inner, line, column)?,
            Type::Nullable(inner) => {
                self.resolve(inner, line, column)?;
                if matches!(**inner, Type::Nullable(_)) {
                    *ty = *inner.clone();
                }
            }
            Type::Class(name) if !self.known_types.contains(name) => {
                return Err(format!("{line}:{column}: unknown class type '{name}'"));
            }
            _ => {}
        }
        Ok(())
    }

    fn request(
        &mut self,
        target: Target,
        mut args: Vec<Type>,
        line: usize,
        column: usize,
    ) -> Result<String, String> {
        let (base, arity) = match &target {
            Target::Function(name) => (
                name.as_str(),
                self.functions.get(name).map(|f| f.type_params.len()),
            ),
            Target::Class(name) => (
                name.as_str(),
                self.classes.get(name).map(|(c, _)| c.type_params.len()),
            ),
            Target::Result => ("result", Some(2)),
        };
        let Some(arity) = arity else {
            return Err(format!("{line}:{column}: unknown generic '{base}'"));
        };
        if arity != args.len() {
            return Err(format!(
                "{line}:{column}: '{base}' expects {arity} type argument(s), got {}",
                args.len()
            ));
        }
        for arg in &mut args {
            self.resolve(arg, line, column)?;
        }
        if target == Target::Result && args.iter().any(|ty| matches!(ty, Type::Nullable(_))) {
            return Err(format!(
                "{line}:{column}: Result payload types must be non-nullable"
            ));
        }
        let base = base.to_owned();
        let key = Key { target, args };
        if let Some(existing) = self.instances.get(&key) {
            return Ok(existing.clone());
        }
        if self.instances.len() >= LIMIT {
            return Err(format!(
                "{line}:{column}: generic specialization limit exceeded ({LIMIT})"
            ));
        }
        // Prefer readable diagnostics. The structural key is authoritative:
        // e.g. a class named \int and the primitive int can print alike.
        // Bound the spelling when recursive uses double their arguments.
        let args = key
            .args
            .iter()
            .map(Type::name)
            .collect::<Vec<_>>()
            .join(",");
        let mut name = format!("{base}<{args}>");
        if name.len() > 256 || self.instances.values().any(|other| other == &name) {
            name = format!("{base}#{}", self.instances.len());
        }
        // Register before visiting the body, so recursion can refer to itself.
        if key.target == Target::Result {
            self.results.insert(name.clone());
        }
        self.instances.insert(key.clone(), name.clone());
        self.pending.push_back(Request {
            key,
            name: name.clone(),
            line,
            column,
        });
        Ok(name)
    }
}

impl VisitMut for Specializer {
    fn visit(&mut self, expr: &mut Expr) -> Result<(), String> {
        self.children(expr)?;
        let ExprKind::Generic(target, args) = &mut expr.kind else {
            return Ok(());
        };
        let (line, column) = (expr.line, expr.column);
        let args = std::mem::take(args);
        expr.kind = match target {
            GenericUse::Call(name, types) => {
                let name = self.request(
                    Target::Function(name.clone()),
                    std::mem::take(types),
                    line,
                    column,
                )?;
                ExprKind::Call(name, args)
            }
            GenericUse::Construct(ty) => {
                self.resolve(ty, line, column)?;
                let Type::Class(name) = ty else {
                    return Err(format!("{line}:{column}: new requires a class type"));
                };
                if self.results.contains(name) {
                    return Err(format!("{line}:{column}: construct Result with ok or err"));
                }
                ExprKind::New(name.clone(), args)
            }
            GenericUse::Case(ty, case) => {
                self.resolve(ty, line, column)?;
                let Type::Class(name) = ty else {
                    return Err(format!("{line}:{column}: expected an enum type"));
                };
                ExprKind::EnumCase(name.clone(), case.clone())
            }
            GenericUse::Result(ok, types) => {
                let name = self.request(Target::Result, std::mem::take(types), line, column)?;
                ExprKind::Call(factory_name(&name, *ok), args)
            }
        };
        Ok(())
    }
}

fn factory_name(name: &str, ok: bool) -> String {
    let factory = if ok { "ok" } else { "err" };
    name.replacen("result", factory, 1)
}

// Typed factories check the active payload before the constructor widens it
// to the nullable storage type. Only this pass can name the constructor.
fn result_declarations(
    program: &mut Program,
    name: String,
    args: Vec<Type>,
    line: usize,
    column: usize,
) {
    let params = vec![
        ("ok".to_string(), Type::Bool),
        (
            "value".to_string(),
            Type::Nullable(Box::new(args[0].clone())),
        ),
        (
            "error".to_string(),
            Type::Nullable(Box::new(args[1].clone())),
        ),
    ];
    let fields = params
        .iter()
        .map(|(field, ty)| ClassField {
            name: field.clone(),
            ty: ty.clone(),
            readonly: true,
            line,
            column,
        })
        .collect();
    program.classes.push(ClassDecl {
        name: name.clone(),
        type_params: vec![],
        implements: vec![],
        fields,
        line,
        column,
    });
    program.functions.push(Function {
        name: "__construct".into(),
        type_params: vec![],
        owner_class: Some(name.clone()),
        params,
        return_type: Type::Void,
        body: vec![],
        line,
        column,
    });
    let expr = |kind| Expr {
        kind,
        line,
        column,
        ty: Default::default(),
        callee: Default::default(),
    };
    for (index, ty) in args.into_iter().enumerate() {
        let ok = index == 0;
        let mut values = vec![
            expr(ExprKind::Bool(ok)),
            expr(ExprKind::Null),
            expr(ExprKind::Null),
        ];
        values[index + 1] = expr(ExprKind::Variable("payload".into()));
        let value = expr(ExprKind::New(name.clone(), values));
        program.functions.push(Function {
            name: factory_name(&name, ok),
            type_params: vec![],
            owner_class: None,
            params: vec![("payload".into(), ty)],
            return_type: Type::Class(name.clone()),
            body: vec![Stmt {
                kind: StmtKind::Return(Some(value)),
                line,
                column,
            }],
            line,
            column,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::Lexer, parser::Parser};

    fn parse(source: &str) -> Program {
        Parser::new(Lexer::new(source).tokenize().unwrap())
            .parse_program()
            .unwrap()
    }

    #[test]
    fn type_parameters_and_uses_survive_parsing() {
        let mut p = parse("<?php function id<T>(T $x):T{return $x;} echo id<int>(1),ID<INT>(2);");
        assert_eq!(p.functions[0].params[0].1, Type::Parameter("T".into()));
        let StmtKind::Echo(values) = &p.statements[0].kind else {
            panic!()
        };
        assert!(
            matches!(&values[0].kind, ExprKind::Generic(GenericUse::Call(_,args),_) if args == &[Type::Int])
        );
        specialize(&mut p).unwrap();
        assert_eq!(p.functions.len(), 1);
        assert_eq!(p.functions[0].return_type, Type::Int);
        assert!(p.functions[0].type_params.is_empty());
    }

    #[test]
    fn specializes_fields_and_methods_together() {
        let mut p = parse(
            "<?php class Box<T>{function __construct(public readonly T $x){} function get():T{return $this->x;}} $b=new Box<array<int>>([7]);",
        );
        specialize(&mut p).unwrap();
        let class = &p.classes[0];
        assert_eq!(class.fields[0].ty, Type::Array(Box::new(Type::Int)));
        assert_eq!(p.functions[1].return_type, class.fields[0].ty);
        assert!(
            p.functions
                .iter()
                .all(|f| f.owner_class.as_ref() == Some(&class.name))
        );
    }

    #[test]
    fn result_factories_share_a_single_class() {
        let mut p = parse("<?php $r=ok<int,string>(1);$s=err<int,string>('oops');");
        specialize(&mut p).unwrap();
        assert_eq!(p.classes.len(), 1);
        assert!(p.classes[0].fields.iter().all(|field| field.readonly));
        assert_eq!(
            p.classes[0].fields[1].ty,
            Type::Nullable(Box::new(Type::Int))
        );
    }

    #[test]
    fn comparison_and_unused_template_do_not_create_instances() {
        let mut p = parse("<?php function id<T>(T $x):T{return $x;} const id=1; echo id < 2;");
        specialize(&mut p).unwrap();
        assert!(p.functions.is_empty());
        let StmtKind::Echo(values) = &p.statements[0].kind else {
            panic!()
        };
        assert!(matches!(
            values[0].kind,
            ExprKind::Binary(_, BinaryOp::Less, _)
        ));
    }

    #[test]
    fn recursion_reuses_the_pending_instance() {
        let mut p =
            parse("<?php function looped<T>(T $x):T{return looped<T>($x);} looped<bool>(false);");
        specialize(&mut p).unwrap();
        assert_eq!(p.functions.len(), 1);
    }

    #[test]
    fn expanding_recursion_is_bounded() {
        let mut p =
            parse("<?php function recur<T>(T $x):T{return recur<array<T>>([$x]);} recur<int>(1);");
        assert!(
            specialize(&mut p)
                .unwrap_err()
                .contains("specialization limit")
        );
    }

    #[test]
    fn diagnostics_show_concrete_types() {
        let err = crate::compile_source(
            "<?php class Box<T>{} function id<T>(T $x):T{return $x;} id<Box<int>>(false);",
        )
        .unwrap_err();
        assert!(
            err.contains("id<box<int>> has type bool, expected box<int>"),
            "{err}"
        );
        let err = crate::compile_source("<?php ok<int,string>(false);").unwrap_err();
        assert!(
            err.contains("ok<int,string> has type bool, expected int"),
            "{err}"
        );
    }

    #[test]
    fn wrong_arity_points_at_use() {
        let mut p = parse("<?php class Pair<A,B>{}\nfunction example(\n    Pair<int> $p):void{}");
        let err = specialize(&mut p).unwrap_err();
        assert!(
            err.starts_with("3:9:") && err.contains("expects 2"),
            "{err}"
        );
    }

    #[test]
    fn rejects_invalid_substitutions() {
        for (source, diagnostic) in [
            (
                "<?php function make<T>():T{return new T();} make<int>();",
                "new requires a class",
            ),
            (
                "<?php function make<T>():T{return new T();} make<Result<int,string>>();",
                "construct Result with ok or err",
            ),
            (
                "<?php function red<T>():T{return T::Red;} red<bool>();",
                "expected an enum",
            ),
            (
                "<?php function f<K>(map<K,int> $m):void{} f<int>([]);",
                "map keys must have type string",
            ),
            ("<?php ok<?int,string>(null);", "non-nullable"),
        ] {
            let err = crate::compile_source(source).unwrap_err();
            assert!(err.contains(diagnostic), "{err}");
        }
    }

    #[test]
    fn duplicate_parameters_and_declarations_fail_before_instantiation() {
        for (source, diagnostic) in [
            (
                "<?php function f<T,T>():void{}",
                "duplicate generic parameter",
            ),
            (
                "<?php function f<T>():void{} function F<U>():void{}",
                "duplicate function",
            ),
            ("<?php class A<T>{} class a<U>{}", "duplicate type"),
        ] {
            let err = crate::compile_source(source).unwrap_err();
            assert!(err.contains(diagnostic), "{err}");
        }
    }
}
