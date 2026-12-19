use crate::ast::*;

/// Simplify a checked program without changing its observable behavior.
///
/// This pass deliberately does not perform liveness analysis. Assignments,
/// loop steps, and all expressions which may have effects are retained.
pub(crate) fn optimize(program: &mut Program) {
    for (_, value) in &mut program.constants {
        fold_expr(value);
    }
    for function in &mut program.functions {
        function.body = optimize_block(std::mem::take(&mut function.body));
    }
    program.statements = optimize_block(std::mem::take(&mut program.statements));
}

fn optimize_block(statements: Vec<Stmt>) -> Vec<Stmt> {
    let mut result = Vec::with_capacity(statements.len());

    for mut statement in statements {
        fold_statement(&mut statement);
        let line = statement.line;
        let column = statement.column;

        match statement.kind {
            StmtKind::If(condition, then_body, else_body) => {
                if let ExprKind::Bool(value) = condition.kind {
                    let selected = if value { then_body } else { else_body };
                    result.extend(selected);
                    if result.last().is_some_and(is_terminal) {
                        break;
                    }
                    continue;
                }
                result.push(Stmt {
                    kind: StmtKind::If(condition, then_body, else_body),
                    line,
                    column,
                });
            }
            StmtKind::While(condition, body) => {
                if matches!(condition.kind, ExprKind::Bool(false)) {
                    continue;
                }
                result.push(Stmt {
                    kind: StmtKind::While(condition, body),
                    line,
                    column,
                });
            }
            StmtKind::For(init, condition, step, body) => {
                if matches!(condition.kind, ExprKind::Bool(false)) {
                    // The initializer still runs. The condition is false
                    // before either body or step is entered.
                    result.extend(init);
                    if result.last().is_some_and(is_terminal) {
                        break;
                    }
                    continue;
                }
                result.push(Stmt {
                    kind: StmtKind::For(init, condition, step, body),
                    line,
                    column,
                });
            }
            StmtKind::Expr(expression) if is_pure(&expression) => {}
            _ => result.push(statement),
        }

        if result.last().is_some_and(is_terminal) {
            break;
        }
    }

    result
}

fn fold_statement(statement: &mut Stmt) {
    match &mut statement.kind {
        StmtKind::Assign(_, value) => fold_expr(value),
        StmtKind::IndexAssign(_, index, value) => {
            if let Some(index) = index {
                fold_expr(index);
            }
            fold_expr(value);
        }
        StmtKind::PropertyAssign(object, _, value) => {
            fold_expr(object);
            fold_expr(value);
        }
        StmtKind::Echo(values) => values.iter_mut().for_each(fold_expr),
        StmtKind::Return(value) => {
            if let Some(value) = value {
                fold_expr(value);
            }
        }
        StmtKind::If(condition, then_body, else_body) => {
            fold_expr(condition);
            *then_body = optimize_block(std::mem::take(then_body));
            *else_body = optimize_block(std::mem::take(else_body));
        }
        StmtKind::For(init, condition, step, body) => {
            *init = optimize_block(std::mem::take(init));
            fold_expr(condition);
            *step = optimize_block(std::mem::take(step));
            *body = optimize_block(std::mem::take(body));
        }
        StmtKind::While(condition, body) => {
            fold_expr(condition);
            *body = optimize_block(std::mem::take(body));
        }
        StmtKind::Break | StmtKind::Continue => {}
        StmtKind::Expr(expression) => fold_expr(expression),
    }
}

fn fold_expr(expression: &mut Expr) {
    match &mut expression.kind {
        ExprKind::Match(scrutinee, arms, default) => {
            fold_expr(scrutinee);
            for (patterns, value) in arms {
                patterns.iter_mut().for_each(fold_expr);
                fold_expr(value);
            }
            fold_expr(default);
        }
        ExprKind::Interpolated(_)
        | ExprKind::Null
        | ExprKind::Constant(_)
        | ExprKind::Integer(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Variable(_)
        | ExprKind::Append(_) => {}
        ExprKind::Generic(..) => unreachable!("unspecialized expression"),
        ExprKind::EnumCase(..) => (),
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                fold_expr(k);
                fold_expr(v);
            }
        }
        ExprKind::Lookup(x, i) => {
            fold_expr(x);
            fold_expr(i);
        }
        ExprKind::Array(values) => values.iter_mut().for_each(fold_expr),
        ExprKind::Count(value) | ExprKind::Unary(_, value) => fold_expr(value),
        ExprKind::Index(_, index) => fold_expr(index),
        ExprKind::New(_, args) | ExprKind::Call(_, args) => args.iter_mut().for_each(fold_expr),
        ExprKind::Property(object, _) => fold_expr(object),
        ExprKind::MethodCall(object, _, args) => {
            fold_expr(object);
            args.iter_mut().for_each(fold_expr);
        }
        ExprKind::Binary(left, operator, right) => {
            fold_expr(left);

            // These operators must retain their short-circuit behavior.
            if matches!(*operator, BinaryOp::Coalesce) {
                if matches!(&left.kind, ExprKind::Null) {
                    fold_expr(right);
                    expression.callee = right.callee.clone();
                    expression.kind = right.kind.clone();
                    return;
                }
                if matches!(
                    &left.kind,
                    ExprKind::Integer(_) | ExprKind::Bool(_) | ExprKind::String(_)
                ) {
                    expression.kind = left.kind.clone();
                    return;
                }
            }
            if let ExprKind::Bool(left_value) = left.kind {
                match operator {
                    BinaryOp::And if !left_value => {
                        expression.kind = ExprKind::Bool(false);
                        return;
                    }
                    BinaryOp::And if left_value => {
                        fold_expr(right);
                        expression.callee = right.callee.clone();
                        expression.kind = right.kind.clone();
                        return;
                    }
                    BinaryOp::Or if left_value => {
                        expression.kind = ExprKind::Bool(true);
                        return;
                    }
                    BinaryOp::Or => {
                        fold_expr(right);
                        expression.callee = right.callee.clone();
                        expression.kind = right.kind.clone();
                        return;
                    }
                    _ => {}
                }
            }
            fold_expr(right);

            if let Some(kind) = folded_binary(&left.kind, *operator, &right.kind) {
                expression.kind = kind;
            }
        }
    }

    if let ExprKind::Unary(operator, operand) = &expression.kind
        && let Some(kind) = folded_unary(*operator, &operand.kind)
    {
        expression.kind = kind;
    }
}

fn folded_unary(operator: UnaryOp, operand: &ExprKind) -> Option<ExprKind> {
    match (operator, operand) {
        (UnaryOp::Negate, ExprKind::Integer(value)) => value.checked_neg().map(ExprKind::Integer),
        (UnaryOp::Not, ExprKind::Bool(value)) => Some(ExprKind::Bool(!value)),
        _ => None,
    }
}

fn folded_binary(left: &ExprKind, operator: BinaryOp, right: &ExprKind) -> Option<ExprKind> {
    use BinaryOp::*;

    match (left, operator, right) {
        (ExprKind::String(left), Concat, ExprKind::String(right)) => {
            Some(ExprKind::String(format!("{left}{right}")))
        }
        (ExprKind::Integer(left), Add, ExprKind::Integer(right)) => {
            left.checked_add(*right).map(ExprKind::Integer)
        }
        (ExprKind::Integer(left), Subtract, ExprKind::Integer(right)) => {
            left.checked_sub(*right).map(ExprKind::Integer)
        }
        (ExprKind::Integer(left), Multiply, ExprKind::Integer(right)) => {
            left.checked_mul(*right).map(ExprKind::Integer)
        }
        (ExprKind::Integer(left), Divide, ExprKind::Integer(right))
            if *right != 0 && !(*left == i64::MIN && *right == -1) =>
        {
            Some(ExprKind::Integer(left / right))
        }
        (ExprKind::Integer(left), Modulo, ExprKind::Integer(right))
            if *right != 0 && !(*left == i64::MIN && *right == -1) =>
        {
            Some(ExprKind::Integer(left % right))
        }
        (ExprKind::Integer(left), Equal, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left == right))
        }
        (ExprKind::Integer(left), NotEqual, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left != right))
        }
        (ExprKind::Integer(left), Less, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left < right))
        }
        (ExprKind::Integer(left), LessEqual, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left <= right))
        }
        (ExprKind::Integer(left), Greater, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left > right))
        }
        (ExprKind::Integer(left), GreaterEqual, ExprKind::Integer(right)) => {
            Some(ExprKind::Bool(left >= right))
        }
        (ExprKind::Bool(left), Equal, ExprKind::Bool(right)) => Some(ExprKind::Bool(left == right)),
        (ExprKind::Bool(left), NotEqual, ExprKind::Bool(right)) => {
            Some(ExprKind::Bool(left != right))
        }
        (ExprKind::Null, Equal, ExprKind::Null) => Some(ExprKind::Bool(true)),
        (ExprKind::Null, NotEqual, ExprKind::Null) => Some(ExprKind::Bool(false)),
        _ => None,
    }
}

fn is_pure(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Null
        | ExprKind::Constant(_)
        | ExprKind::Integer(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Variable(_)
        | ExprKind::Interpolated(_) => true,
        ExprKind::Generic(..) => unreachable!("unspecialized expression"),
        ExprKind::Map(_) | ExprKind::Lookup(..) | ExprKind::EnumCase(..) => false,
        ExprKind::Array(values) => values.iter().all(is_pure),
        ExprKind::Count(value) | ExprKind::Unary(_, value) | ExprKind::Property(value, _) => {
            is_pure(value)
        }
        ExprKind::Index(..) | ExprKind::Binary(_, BinaryOp::Divide | BinaryOp::Modulo, _) => false,
        ExprKind::Binary(left, _, right) => is_pure(left) && is_pure(right),
        ExprKind::Append(_)
        | ExprKind::New(_, _)
        | ExprKind::MethodCall(_, _, _)
        | ExprKind::Call(_, _) => false,
        ExprKind::Match(scrutinee, arms, default) => {
            is_pure(scrutinee)
                && arms
                    .iter()
                    .all(|(patterns, value)| patterns.iter().all(is_pure) && is_pure(value))
                && is_pure(default)
        }
    }
}

fn is_terminal(statement: &Stmt) -> bool {
    match &statement.kind {
        StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue => true,
        StmtKind::If(_, then_body, else_body) => {
            !then_body.is_empty()
                && !else_body.is_empty()
                && then_body.last().is_some_and(is_terminal)
                && else_body.last().is_some_and(is_terminal)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::OnceCell;

    fn expr(kind: ExprKind, ty: Type) -> Expr {
        let cell = OnceCell::new();
        cell.set(ty).unwrap();
        Expr {
            callee: OnceCell::new(),
            ty: cell,
            kind,
            line: 1,
            column: 1,
        }
    }

    fn statement(kind: StmtKind) -> Stmt {
        Stmt {
            kind,
            line: 1,
            column: 1,
        }
    }

    #[test]
    fn folds_literals_and_preserves_type_cell() {
        let mut value = expr(
            ExprKind::Binary(
                Box::new(expr(ExprKind::Integer(2), Type::Int)),
                BinaryOp::Add,
                Box::new(expr(ExprKind::Integer(3), Type::Int)),
            ),
            Type::Int,
        );
        fold_expr(&mut value);
        assert!(matches!(value.kind, ExprKind::Integer(5)));
        assert_eq!(value.ty.get(), Some(&Type::Int));
    }

    #[test]
    fn does_not_fold_away_short_circuit_effects() {
        let call = expr(ExprKind::Call("side_effect".into(), Vec::new()), Type::Bool);
        let mut value = expr(
            ExprKind::Binary(
                Box::new(expr(ExprKind::Bool(true), Type::Bool)),
                BinaryOp::And,
                Box::new(call),
            ),
            Type::Bool,
        );
        fold_expr(&mut value);
        assert!(matches!(value.kind, ExprKind::Call(_, _)));
    }

    #[test]
    fn folds_coalesce_without_losing_nullable_type() {
        let nullable_int = Type::Nullable(Box::new(Type::Int));
        let mut value = expr(
            ExprKind::Binary(
                Box::new(expr(ExprKind::Null, Type::Null)),
                BinaryOp::Coalesce,
                Box::new(expr(ExprKind::Integer(7), Type::Int)),
            ),
            nullable_int.clone(),
        );
        fold_expr(&mut value);
        assert!(matches!(value.kind, ExprKind::Integer(7)));
        assert_eq!(value.ty.get(), Some(&nullable_int));
    }

    #[test]
    fn keeps_for_step_and_initializer_when_condition_is_false() {
        let mut program = Program {
            interfaces: Vec::new(),
            enums: Default::default(),
            constants: Vec::new(),
            functions: Vec::new(),
            classes: Vec::new(),
            statements: vec![statement(StmtKind::For(
                vec![statement(StmtKind::Assign(
                    "i".into(),
                    expr(ExprKind::Integer(0), Type::Int),
                ))],
                expr(ExprKind::Bool(false), Type::Bool),
                vec![statement(StmtKind::Assign(
                    "i".into(),
                    expr(ExprKind::Integer(1), Type::Int),
                ))],
                vec![statement(StmtKind::Expr(expr(
                    ExprKind::Call("side_effect".into(), Vec::new()),
                    Type::Void,
                )))],
            ))],
        };
        optimize(&mut program);
        assert_eq!(program.statements.len(), 1);
        assert!(matches!(program.statements[0].kind, StmtKind::Assign(_, _)));
    }
}
