use super::*;

impl CodeGenerator<'_> {
    pub(super) fn binary(
        &mut self,
        left: &Expr,
        op: BinaryOp,
        right: &Expr,
    ) -> Result<(String, Type), String> {
        if matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Coalesce) {
            let (v, t) = self.emit_expression(left)?;
            if t == Type::Null {
                return self.emit_expression(right);
            }
            let rhs = self.fresh_label("rhs");
            let keep = self.fresh_label("keep");
            let end = self.fresh_label("merge");
            let result = self.fresh_temp();
            let test = match op {
                BinaryOp::Coalesce => self.instruction("w", format!("cnel {v}, 0")),
                BinaryOp::And => self.instruction("w", format!("ceqw {v}, 0")),
                _ => v.clone(),
            };
            writeln!(self.output, "    jnz {test}, {keep}, {rhs}\n{keep}").unwrap();
            let out = match (&t, right.ty.get().unwrap()) {
                (Type::Nullable(_), Type::Null | Type::Nullable(_)) => t.clone(),
                (Type::Nullable(inner), _) => (**inner).clone(),
                (_, rhs) => rhs.clone(),
            };
            let value = if let Type::Nullable(inner) = &t
                && out == **inner
                && !inner.managed()
            {
                let x = self.instruction(inner.qbe(), format!("load{} {v}", inner.qbe()));
                self.release(&v, &t);
                x
            } else {
                v
            };
            let w = out.qbe();
            writeln!(
                self.output,
                "    {result} ={w} copy {value}\n    jmp {end}\n{rhs}"
            )
            .unwrap();
            let (fallback, _) = self.emit_expression(right)?;
            writeln!(
                self.output,
                "    {result} ={w} copy {fallback}\n    jmp {end}\n{end}"
            )
            .unwrap();
            return Ok((result, out));
        }

        let (a, ta) = self.emit_expression(left)?;
        let (b, tb) = self.emit_expression(right)?;
        let result = match op {
            BinaryOp::Concat => {
                let result = self.join_strings(&[a.clone(), b.clone()]);
                self.release(&a, &ta);
                self.release(&b, &tb);
                return Ok((result, Type::String));
            }
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply => {
                let instruction = match op {
                    BinaryOp::Add => "add",
                    BinaryOp::Subtract => "sub",
                    BinaryOp::Multiply => "mul",
                    _ => unreachable!(),
                };
                self.instruction("l", format!("{instruction} {a}, {b}"))
            }
            BinaryOp::Divide | BinaryOp::Modulo => {
                let valid = self.instruction("w", format!("cnel {b}, 0"));
                self.guard(valid, "division");
                if op == BinaryOp::Modulo {
                    let neg = self.instruction("w", format!("ceql {b}, -1"));
                    let delta = self.instruction("l", format!("extuw {neg}"));
                    let delta = self.instruction("l", format!("mul {delta}, 2"));
                    let divisor = self.instruction("l", format!("add {b}, {delta}"));
                    return Ok((
                        self.instruction("l", format!("rem {a}, {divisor}")),
                        Type::Int,
                    ));
                }
                let min = self.instruction("w", format!("cnel {a}, -9223372036854775808"));
                let minus_one = self.instruction("w", format!("cnel {b}, -1"));
                let valid = self.instruction("w", format!("or {min}, {minus_one}"));
                self.guard(valid, "overflow");
                self.instruction("l", format!("div {a}, {b}"))
            }
            BinaryOp::Equal | BinaryOp::NotEqual => {
                let equal = self.equal(&a, &ta, &b, &tb);
                if op == BinaryOp::Equal {
                    equal
                } else {
                    self.instruction("w", format!("xor {equal}, 1"))
                }
            }
            BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
                let instruction = match op {
                    BinaryOp::Less => "csltl",
                    BinaryOp::LessEqual => "cslel",
                    BinaryOp::Greater => "csgtl",
                    BinaryOp::GreaterEqual => "csgel",
                    _ => unreachable!(),
                };
                self.instruction("w", format!("{instruction} {a}, {b}"))
            }
            BinaryOp::And | BinaryOp::Or | BinaryOp::Coalesce => unreachable!(),
        };
        self.release(&a, &ta);
        self.release(&b, &tb);
        Ok((
            result,
            if matches!(
                op,
                BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
            ) {
                Type::Bool
            } else {
                Type::Int
            },
        ))
    }

    pub(super) fn equal(&mut self, a: &str, ta: &Type, b: &str, tb: &Type) -> String {
        if *ta == Type::Null {
            if !matches!(tb, Type::Null | Type::Nullable(_)) {
                return "0".into();
            }
            return self.instruction("w", format!("ceql {b}, 0"));
        }
        if *tb == Type::Null {
            if !matches!(ta, Type::Nullable(_)) {
                return "0".into();
            }
            return self.instruction("w", format!("ceql {a}, 0"));
        }

        if matches!(ta, Type::Nullable(_)) || matches!(tb, Type::Nullable(_)) {
            return self.nullable_equal(a, ta, b, tb);
        }
        let (a, ta) = self.unwrap_nullable(a, ta);
        let (b, tb) = self.unwrap_nullable(b, tb);
        if ta == Type::String && tb == Type::String {
            return self.string_equal(&a, &b);
        }
        let width = if ta.qbe() == "w" || tb.qbe() == "w" {
            "w"
        } else {
            "l"
        };
        self.instruction("w", format!("ceq{width} {a}, {b}"))
    }

    fn nullable_equal(&mut self, a: &str, ta: &Type, b: &str, tb: &Type) -> String {
        let result = self.fresh_temp();
        let yes = self.fresh_label("nullable_equal_yes");
        let no = self.fresh_label("nullable_equal_no");
        let compare = self.fresh_label("nullable_equal_compare");
        let end = self.fresh_label("nullable_equal_end");

        if matches!(ta, Type::Nullable(_)) {
            let a_present = self.instruction("w", format!("cnel {a}, 0"));
            let a_nonnull = self.fresh_label("nullable_equal_a_present");
            let a_null = self.fresh_label("nullable_equal_a_null");
            writeln!(
                self.output,
                "    jnz {a_present}, {a_nonnull}, {a_null}\n{a_null}"
            )
            .unwrap();
            if matches!(tb, Type::Nullable(_)) {
                let b_null = self.instruction("w", format!("ceql {b}, 0"));
                writeln!(self.output, "    jnz {b_null}, {yes}, {no}\n{a_nonnull}").unwrap();
            } else {
                writeln!(self.output, "    jmp {no}\n{a_nonnull}").unwrap();
            }
        }
        if matches!(tb, Type::Nullable(_)) {
            let b_present = self.instruction("w", format!("cnel {b}, 0"));
            let b_nonnull = self.fresh_label("nullable_equal_b_present");
            writeln!(
                self.output,
                "    jnz {b_present}, {b_nonnull}, {no}\n{b_nonnull}"
            )
            .unwrap();
        }
        writeln!(self.output, "    jmp {compare}\n{compare}").unwrap();
        let (a_value, a_type) = self.unwrap_nullable(a, ta);
        let (b_value, b_type) = self.unwrap_nullable(b, tb);
        let equal = if a_type == Type::String && b_type == Type::String {
            self.string_equal(&a_value, &b_value)
        } else {
            let width = if a_type.qbe() == "w" || b_type.qbe() == "w" {
                "w"
            } else {
                "l"
            };
            self.instruction("w", format!("ceq{width} {a_value}, {b_value}"))
        };
        writeln!(self.output, "    jnz {equal}, {yes}, {no}\n{yes}").unwrap();
        writeln!(
            self.output,
            "    {result} =w copy 1\n    jmp {end}\n{no}\n    {result} =w copy 0\n{end}"
        )
        .unwrap();
        result
    }

    fn unwrap_nullable(&mut self, value: &str, ty: &Type) -> (String, Type) {
        match ty {
            Type::Nullable(inner) if !inner.managed() => (
                self.instruction(inner.qbe(), format!("load{} {value}", inner.qbe())),
                (**inner).clone(),
            ),
            Type::Nullable(inner) => (value.into(), (**inner).clone()),
            _ => (value.into(), ty.clone()),
        }
    }

    fn string_equal(&mut self, a: &str, b: &str) -> String {
        let result = self.fresh_temp();
        let alen = self.length(a);
        let blen = self.length(b);
        let same_length = self.instruction("w", format!("ceql {alen}, {blen}"));
        let check = self.fresh_label("string_equal_check");
        let done = self.fresh_label("string_equal_done");
        writeln!(
            self.output,
            "    {result} =w copy 0\n    jnz {same_length}, {check}, {done}\n{check}"
        )
        .unwrap();
        let ap = self.instruction("l", format!("loadl {a}"));
        let bp = self.instruction("l", format!("loadl {b}"));
        let cmp = self.instruction("w", format!("call $memcmp(l {ap}, l {bp}, l {alen})"));
        writeln!(
            self.output,
            "    {result} =w ceqw {cmp}, 0\n    jmp {done}\n{done}"
        )
        .unwrap();
        result
    }
}
