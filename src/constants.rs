// Resolve constants before checking function bodies. No storage survives lowering.
use crate::ast::*;
use std::collections::BTreeMap;

#[derive(Default)]
struct Constants {
    enums: BTreeMap<String, Vec<String>>,
    pending: BTreeMap<String, Expr>,
    values: BTreeMap<String, ExprKind>,
}
pub(crate) fn resolve(program: &mut Program) -> Result<(), String> {
    let mut table = Constants {
        enums: program.enums.clone(),
        ..Default::default()
    };
    fn normalize(t: &mut Type, enums: &BTreeMap<String, Vec<String>>) {
        match t {
            Type::Class(n) if enums.contains_key(n) => *t = Type::Enum(n.clone()),
            Type::Map(v) | Type::Nullable(v) | Type::Array(v) => normalize(v, enums),
            _ => (),
        }
    }
    for f in &mut program.functions {
        for (_, t) in &mut f.params {
            normalize(t, &program.enums);
        }
        normalize(&mut f.return_type, &program.enums);
    }
    for c in &mut program.classes {
        if program.enums.contains_key(&c.name) {
            return Err(format!(
                "{}:{}: duplicate type {}",
                c.line, c.column, c.name
            ));
        }
        for field in &mut c.fields {
            normalize(&mut field.ty, &program.enums);
        }
    }

    for (name, e) in program.constants.drain(..) {
        if table.pending.contains_key(&name) {
            return Err(format!(
                "{}:{}: duplicate constant '{name}'",
                e.line, e.column
            ));
        }
        table.pending.insert(name, e);
    }
    while let Some((name, e)) = table.pending.first_key_value() {
        table.lookup(&name.clone(), e.line, e.column)?;
    }
    for f in &mut program.functions {
        table.block(&mut f.body)?;
    }
    table.block(&mut program.statements)
}
impl Constants {
    fn lookup(&mut self, name: &str, line: usize, column: usize) -> Result<ExprKind, String> {
        if let Some(value) = self.values.get(name) {
            return Ok(value.clone());
        }
        let Some(mut expr) = self.pending.remove(name) else {
            return Err(format!(
                "{line}:{column}: unknown or cyclic constant '{name}'"
            ));
        };
        self.visit(&mut expr)?;
        crate::check::check_constant_expression(&expr)?;
        let value = fold(&expr)?;
        self.values.insert(name.into(), value.clone());
        Ok(value)
    }
    fn block(&mut self, body: &mut [Stmt]) -> Result<(), String> {
        use StmtKind::*;
        for stmt in body {
            match &mut stmt.kind {
                Assign(_, e) | Expr(e) | Return(Some(e)) => self.visit(e)?,
                IndexAssign(_, i, e) => {
                    if let Some(i) = i {
                        self.visit(i)?;
                    }
                    self.visit(e)?;
                }
                PropertyAssign(o, _, e) => {
                    self.visit(o)?;
                    self.visit(e)?;
                }
                Echo(args) => self.list(args)?,
                If(c, a, b) => {
                    self.visit(c)?;
                    self.block(a)?;
                    self.block(b)?;
                }
                While(c, b) => {
                    self.visit(c)?;
                    self.block(b)?;
                }
                For(i, c, s, b) => {
                    self.block(i)?;
                    self.visit(c)?;
                    self.block(s)?;
                    self.block(b)?;
                }
                Return(None) | Break | Continue => (),
            }
        }
        Ok(())
    }
    fn list(&mut self, args: &mut [Expr]) -> Result<(), String> {
        for e in args {
            self.visit(e)?;
        }
        Ok(())
    }
    fn visit(&mut self, e: &mut Expr) -> Result<(), String> {
        use ExprKind::*;
        match &mut e.kind {
            Constant(name) => e.kind = self.lookup(name, e.line, e.column)?,
            Array(a) | Call(_, a) | New(_, a) => self.list(a)?,
            Count(x) | Index(_, x) | Property(x, _) | Unary(_, x) => self.visit(x)?,
            MethodCall(x, _, args) => {
                self.visit(x)?;
                self.list(args)?;
            }
            EnumCase(name, case) => {
                if !self
                    .enums
                    .get(name)
                    .is_some_and(|cases| cases.contains(case))
                {
                    return Err(format!(
                        "{}:{}: unknown enum case {name}::{case}",
                        e.line, e.column
                    ));
                }
            }
            Map(entries) => {
                for (k, v) in entries {
                    self.visit(k)?;
                    self.visit(v)?;
                }
            }
            Lookup(a, b) | Binary(a, _, b) => {
                self.visit(a)?;
                self.visit(b)?;
            }
            Match(x, arms, d) => {
                self.visit(x)?;
                for (keys, v) in arms {
                    self.list(keys)?;
                    self.visit(v)?;
                }
                self.visit(d)?;
            }
            Integer(_) | Bool(_) | String(_) | Null | Variable(_) | Append(_) | Interpolated(_) => {
            }
        }
        Ok(())
    }
}

fn fold(e: &Expr) -> Result<ExprKind, String> {
    use BinaryOp::*;
    use ExprKind::*;
    let invalid = || {
        format!(
            "{}:{}: expected a valid scalar constant expression",
            e.line, e.column
        )
    };
    Ok(match &e.kind {
        EnumCase(..) | Integer(_) | String(_) | Bool(_) | Null => e.kind.clone(),
        Unary(op, x) => match (op, fold(x)?) {
            (UnaryOp::Negate, Integer(n)) => Integer(n.wrapping_neg()),
            (UnaryOp::Not, Bool(v)) => Bool(!v),
            _ => return Err(invalid()),
        },
        Binary(x, And, _) if matches!(fold(x)?, Bool(false)) => Bool(false),
        Binary(x, Or, _) if matches!(fold(x)?, Bool(true)) => Bool(true),
        Binary(x, op, y) => match (fold(x)?, op, fold(y)?) {
            (Integer(a), Add, Integer(b)) => Integer(a.wrapping_add(b)),
            (Integer(a), Subtract, Integer(b)) => Integer(a.wrapping_sub(b)),
            (Integer(a), Multiply, Integer(b)) => Integer(a.wrapping_mul(b)),
            (Integer(a), Divide, Integer(b)) => Integer(a.checked_div(b).ok_or_else(invalid)?),
            (Integer(a), Modulo, Integer(b)) if b != 0 => Integer(a.wrapping_rem(b)),
            (String(a), Concat, String(b)) => String(a + &b),
            (Bool(a), And, Bool(b)) => Bool(a && b),
            (Bool(a), Or, Bool(b)) => Bool(a || b),
            (Integer(a), Less, Integer(b)) => Bool(a < b),
            (Integer(a), LessEqual, Integer(b)) => Bool(a <= b),
            (Integer(a), Greater, Integer(b)) => Bool(a > b),
            (Integer(a), GreaterEqual, Integer(b)) => Bool(a >= b),
            (Integer(a), Equal | NotEqual, Integer(b)) => Bool((a == b) ^ matches!(op, NotEqual)),
            (Bool(a), Equal | NotEqual, Bool(b)) => Bool((a == b) ^ matches!(op, NotEqual)),
            (String(a), Equal | NotEqual, String(b)) => Bool((a == b) ^ matches!(op, NotEqual)),
            _ => return Err(invalid()),
        },
        _ => return Err(invalid()),
    })
}
