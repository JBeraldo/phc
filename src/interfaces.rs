//! Resolve each interface to its one concrete implementation, preserving the
//! declared method set for the checker and the class identity for destruction.
use crate::ast::*;
use crate::check::{function_key, method_key};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn resolve(program: &mut Program) -> Result<(), String> {
    let mut contracts = BTreeMap::new();
    for interface in &program.interfaces {
        if contracts.insert(&interface.name, interface).is_some()
            || program.enums.contains_key(&interface.name)
        {
            return Err(format!(
                "{}:{}: duplicate interface '{}'",
                interface.line, interface.column, interface.name
            ));
        }
    }
    let mut implementations = BTreeMap::new();
    for class in &program.classes {
        for name in &class.implements {
            if !contracts.contains_key(name) {
                return Err(format!(
                    "{}:{}: unknown interface '{name}'",
                    class.line, class.column
                ));
            }
            if implementations.insert(name, &class.name).is_some() {
                return Err(format!(
                    "{}:{}: interface '{name}' has ambiguous implementations",
                    class.line, class.column
                ));
            }
        }
    }
    if contracts.is_empty() {
        return Ok(());
    }
    let methods: BTreeMap<_, _> = program
        .functions
        .iter()
        .filter(|f| f.owner_class.is_some())
        .map(|f| (function_key(f), f))
        .collect();
    let mut types = BTreeMap::new();
    for (name, interface) in contracts {
        let Some(&class) = implementations.get(name) else {
            return Err(format!(
                "{}:{}: interface '{name}' has no implementation",
                interface.line, interface.column
            ));
        };
        let mut allowed = BTreeSet::new();
        for required in &interface.methods {
            let method = &required.name;
            let (line, column) = (required.line, required.column);
            if !allowed.insert(method.to_ascii_lowercase()) {
                return Err(format!(
                    "{line}:{column}: duplicate interface method '{method}'"
                ));
            }
            let Some(actual) = methods.get(&method_key(class, method)) else {
                return Err(format!(
                    "{line}:{column}: '{class}' does not implement '{name}::{method}'"
                ));
            };
            if required.return_type != actual.return_type
                || !required
                    .params
                    .iter()
                    .map(|p| &p.1)
                    .eq(actual.params.iter().map(|p| &p.1))
            {
                return Err(format!(
                    "{}:{}: '{class}::{method}' does not match interface '{name}'",
                    actual.line, actual.column
                ));
            }
        }
        types.insert(
            name,
            Type::Interface(name.clone(), class.clone(), allowed.into_iter().collect()),
        );
    }

    fn replace(ty: &mut Type, types: &BTreeMap<&String, Type>) {
        match ty {
            Type::Class(name) => {
                if let Some(contract) = types.get(name) {
                    *ty = contract.clone();
                }
            }
            Type::Nullable(t) | Type::Array(t) | Type::Map(t) => replace(t, types),
            _ => {}
        }
    }
    for f in &mut program.functions {
        for (_, ty) in &mut f.params {
            replace(ty, &types);
        }
        replace(&mut f.return_type, &types);
    }
    for class in &mut program.classes {
        for field in &mut class.fields {
            replace(&mut field.ty, &types);
        }
    }
    program.interfaces.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::compile_source;

    #[test]
    fn rejects_ambiguous_implementations() {
        let error =
            compile_source("<?php interface I {} class A implements I {} class B implements I {}")
                .unwrap_err();
        assert!(error.contains("ambiguous implementations"));
    }

    #[test]
    fn checks_specialized_method_signatures() {
        let error = compile_source(
            "<?php class Box<T>{} interface I { public function get():Box<int>; }
            class A implements I { function get():Box<string>{return new Box<string>();} }",
        )
        .unwrap_err();
        assert!(error.contains("does not match interface"), "{error}");
    }
}
