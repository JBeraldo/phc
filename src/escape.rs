// A stack candidate has one definition, an inert constructor, scalar fields,
// and no uses other than direct field reads or writes. Unknown uses escape.
use crate::ast::*;
use std::collections::BTreeMap;

pub fn candidates(program: &Program, body: &[Stmt]) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    for stmt in body {
        let StmtKind::Assign(name, e) = &stmt.kind else {
            continue;
        };
        let ExprKind::New(class, _) = &e.kind else {
            continue;
        };
        let Some(decl) = program.classes.iter().find(|c| &c.name == class) else {
            continue;
        };
        if decl.fields.iter().any(|f| f.ty.managed()) {
            continue;
        }
        if let Some(id)=e.callee.get() && !program.functions[*id].body.iter().all(|s| matches!(&s.kind,StmtKind::PropertyAssign(o,_,v) if matches!(&o.kind,ExprKind::Variable(n) if n=="this") && matches!(v.kind,ExprKind::Variable(_)|ExprKind::Integer(_)|ExprKind::Bool(_)))){continue;}
        if body.iter().all(|s| std::ptr::eq(s, stmt) || safe(s, name)) {
            result.insert(name.clone(), decl.fields.len().max(1) * 8);
        }
    }
    result
}
fn safe(s: &Stmt, name: &str) -> bool {
    let ok = |e: &Expr| match &e.kind {
        ExprKind::Variable(n) => n != name,
        ExprKind::Integer(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null => true,
        ExprKind::Property(o, _) => matches!(o.kind, ExprKind::Variable(_)),
        _ => false,
    };
    match &s.kind {
        StmtKind::Assign(n, e) => n != name && ok(e),
        StmtKind::PropertyAssign(o, _, v) => matches!(o.kind, ExprKind::Variable(_)) && ok(v),
        StmtKind::Echo(es) => es.iter().all(ok),
        StmtKind::Return(e) => e.as_ref().is_none_or(ok),
        _ => false,
    }
}
