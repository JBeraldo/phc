mod layout;
mod ownership;
const ERRORS: &[(&str, &str)] = &[
    ("oom", "out of memory"),
    ("bounds", "array index out of bounds"),
    ("division", "division by zero"),
    ("overflow", "integer division overflow"),
    ("io", "output failed"),
];
fn error_message(key: &str) -> &'static str {
    ERRORS.iter().find(|e| e.0 == key).unwrap().1
}

use crate::{ast::*, check::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
struct CodeGenerator<'a> {
    program: &'a Program,
    checked: &'a CheckedProgram<'a>,
    string_ids: BTreeMap<String, usize>,
    output: String,
    drops: BTreeMap<Type, usize>,
    temp: usize,
    label: usize,
    slots: BTreeMap<String, String>,
    break_targets: Vec<String>,
    continue_targets: Vec<String>,
    locals: &'a BTreeMap<String, Type>,
}

pub(crate) fn generate_qbe(checked: &CheckedProgram) -> Result<String, String> {
    let program = checked.program;
    let mut strings = BTreeSet::new();
    for function in &program.functions {
        collect_strings(&function.body, &mut strings);
    }
    collect_strings(&program.statements, &mut strings);
    let string_ids = strings
        .into_iter()
        .enumerate()
        .map(|(id, value)| (value, id))
        .collect();
    let mut generator = CodeGenerator {
        program,
        checked,
        string_ids,
        output: String::new(),
        drops: BTreeMap::new(),
        temp: 0,
        label: 0,
        slots: BTreeMap::new(),
        break_targets: Vec::new(),
        continue_targets: Vec::new(),
        locals: &checked.main_locals,
    };
    generator.emit_data();
    for (index, function) in program.functions.iter().enumerate() {
        generator.emit_function(index, function)?;
    }
    generator.emit_main()?;
    generator.emit_ownership();
    Ok(generator.output)
}

fn collect_strings(statements: &[Stmt], result: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StmtKind::Assign(_, value) | StmtKind::Expr(value) => {
                collect_expr_strings(value, result)
            }
            StmtKind::IndexAssign(_, index, value) => {
                if let Some(index) = index {
                    collect_expr_strings(index, result);
                }
                collect_expr_strings(value, result);
            }
            StmtKind::PropertyAssign(object, _, value) => {
                collect_expr_strings(object, result);
                collect_expr_strings(value, result);
            }
            StmtKind::Echo(values) => {
                for value in values {
                    collect_expr_strings(value, result);
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    collect_expr_strings(value, result);
                }
            }
            StmtKind::If(condition, yes, no) => {
                collect_expr_strings(condition, result);
                collect_strings(yes, result);
                collect_strings(no, result);
            }
            StmtKind::While(condition, body) => {
                collect_expr_strings(condition, result);
                collect_strings(body, result);
            }
            StmtKind::Break | StmtKind::Continue => {}
        }
    }
}

fn collect_expr_strings(expression: &Expr, result: &mut BTreeSet<String>) {
    match &expression.kind {
        ExprKind::String(value) => {
            result.insert(value.clone());
        }
        ExprKind::Interpolated(parts) => {
            result.insert(String::new());
            for part in parts {
                if let StringPart::Text(value) = part {
                    result.insert(value.clone());
                }
            }
        }
        ExprKind::Call(_, args) => {
            for arg in args {
                collect_expr_strings(arg, result);
            }
        }
        ExprKind::New(_, args) => {
            for arg in args {
                collect_expr_strings(arg, result);
            }
        }
        ExprKind::Property(object, _) => collect_expr_strings(object, result),
        ExprKind::MethodCall(object, _, args) => {
            collect_expr_strings(object, result);
            for arg in args {
                collect_expr_strings(arg, result);
            }
        }
        ExprKind::Array(values) => {
            for value in values {
                collect_expr_strings(value, result);
            }
        }
        ExprKind::Index(_, index) => collect_expr_strings(index, result),
        ExprKind::Count(value) | ExprKind::Unary(_, value) => collect_expr_strings(value, result),
        ExprKind::Binary(left, _, right) => {
            collect_expr_strings(left, result);
            collect_expr_strings(right, result);
        }
        _ => {}
    }
}

impl<'a> CodeGenerator<'a> {
    fn emit_data(&mut self) {
        self.output.push_str(
            r#"data $decimal = { b "%lld", b 0 }
data $one = { b 49 }
data $bools = { l $one, l 0, l $one, l 1 }
"#,
        );
        for (key, msg) in ERRORS {
            writeln!(self.output, r#"data ${key} = {{ b "phc: {msg}", b 10 }}"#).unwrap();
        }
        for (value, id) in &self.string_ids {
            writeln!(
                self.output,
                "data $phc_str_{id} = {{ l -1, l $bytes_{id}, l {} }}",
                value.len()
            )
            .unwrap();
            write!(self.output, "data $bytes_{id} = {{").unwrap();
            for byte in value.as_bytes() {
                let _ = write!(self.output, " b {byte},");
            }
            self.output.push_str(" b 0 }\n");
        }
        self.output.push('\n');
    }

    fn allocate_slots(&mut self, locals: &BTreeMap<String, Type>) {
        self.slots.clear();
        for (index, name) in locals.keys().enumerate() {
            self.slots.insert(name.clone(), format!("%slot{index}"));
        }
    }

    fn emit_function(&mut self, index: usize, function: &Function) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.function_locals[index];
        self.allocate_slots(self.locals);

        let mut args = function
            .params
            .iter()
            .enumerate()
            .map(|(i, (_, ty))| {
                format!(
                    "{} %arg{}",
                    ty.qbe(),
                    i + usize::from(function.owner_class.is_some())
                )
            })
            .collect::<Vec<_>>();
        if function.owner_class.is_some() {
            args.insert(0, "l %this_arg".to_string());
        }
        let args = args.join(", ");
        let return_type = if function.return_type == Type::Void {
            String::new()
        } else {
            format!("{} ", function.return_type.qbe())
        };
        let _ = writeln!(
            self.output,
            "function {return_type}$phc_fn_{index}({args}) {{"
        );
        self.output.push_str("@start\n");
        for slot in self.slots.values() {
            let _ = writeln!(self.output, "    {slot} =l alloc8 8\n    storel 0, {slot}");
        }
        if function.owner_class.is_some() {
            let slot = &self.slots["this"];
            self.output
                .push_str(&format!("    storel %this_arg, {slot}\n"));
        }
        for (index, (name, ty)) in function.params.iter().enumerate() {
            let slot = &self.slots[name];
            let arg_index = index + usize::from(function.owner_class.is_some());
            let _ = writeln!(self.output, "    store{} %arg{arg_index}, {slot}", ty.qbe());
        }
        if let Some(owner) = &function.owner_class
            && function.name.eq_ignore_ascii_case("__construct")
        {
            for (i, (name, ty)) in function.params.iter().enumerate() {
                if let Some(field) = self.checked.classes[owner].fields.get(name)
                    && field.readonly
                {
                    let arg = format!("%arg{}", i + 1);
                    self.retain(&arg, ty);
                    let addr = self.instruction("l", format!("add %this_arg, {}", field.offset));
                    writeln!(self.output, "    store{} {arg}, {addr}", ty.qbe()).unwrap();
                }
            }
        }
        let terminated = self.emit_statements(&function.body, &function.return_type)?;
        if !terminated {
            self.cleanup();
            self.output.push_str("    ret\n");
        }
        self.output.push_str("}\n\n");
        Ok(())
    }

    fn emit_main(&mut self) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.main_locals;
        self.allocate_slots(self.locals);
        self.output
            .push_str("export function w $main() {\n@start\n");
        for slot in self.slots.values() {
            let _ = writeln!(self.output, "    {slot} =l alloc8 8\n    storel 0, {slot}");
        }
        let terminated = self.emit_statements(&self.program.statements, &Type::Void)?;
        if !terminated {
            self.cleanup();
            self.output.push_str("    ret 0\n");
        }
        self.output.push_str("}\n");
        Ok(())
    }

    fn fresh_temp(&mut self) -> String {
        let value = format!("%t{}", self.temp);
        self.temp += 1;
        value
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        let value = format!("@{prefix}{}", self.label);
        self.label += 1;
        value
    }

    fn emit_statements(&mut self, statements: &[Stmt], return_type: &Type) -> Result<bool, String> {
        for statement in statements {
            let terminated = match &statement.kind {
                StmtKind::Assign(name, expression) => {
                    let (value, ty) = self.emit_expression(expression)?;
                    let slot = self
                        .slots
                        .get(name)
                        .ok_or_else(|| format!("internal error: missing slot for '${name}'"))?
                        .clone();
                    self.clear(&slot, &ty);
                    let _ = writeln!(self.output, "    store{} {value}, {slot}", ty.qbe());
                    false
                }
                StmtKind::IndexAssign(name, index, expression) => {
                    let array_type = self
                        .locals
                        .get(name)
                        .ok_or_else(|| format!("internal error: missing array type for '${name}'"))?
                        .clone();
                    let element_type = array_type
                        .array_element()
                        .ok_or_else(|| format!("internal error: '${name}' is not an array"))?;
                    let array = self.instruction("l", format!("loadl {}", self.slots[name]));
                    let idx = index
                        .as_ref()
                        .map(|i| self.emit_expression(i).map(|v| v.0))
                        .transpose()?;
                    let (value, _) = self.emit_expression(expression)?;
                    let addr = self.element(&array, idx.as_deref(), &element_type);
                    if idx.is_some() {
                        self.clear(&addr, &element_type);
                    }
                    writeln!(
                        self.output,
                        "    store{} {value}, {addr}",
                        element_type.qbe()
                    )
                    .unwrap();
                    false
                }
                StmtKind::PropertyAssign(object, field, rhs) => {
                    let (addr, ty, base, owner) = self.field_address(object, field)?;
                    let (value, _) = self.emit_expression(rhs)?;
                    self.clear(&addr, &ty);
                    writeln!(self.output, "    store{} {value}, {addr}", ty.qbe()).unwrap();
                    self.release(&base, &owner);
                    false
                }
                StmtKind::Echo(expressions) => {
                    for expression in expressions {
                        let (value, ty) = self.emit_expression(expression)?;
                        self.emit_echo(&value, ty.clone());
                        self.release(&value, &ty);
                    }
                    false
                }
                StmtKind::Return(value) => {
                    if let Some(expression) = value {
                        let (value, _) = self.emit_expression(expression)?;
                        self.cleanup();
                        let _ = writeln!(self.output, "    ret {value}");
                    } else if *return_type == Type::Void {
                        self.cleanup();
                        self.output.push_str("    ret\n");
                    } else {
                        return Err("internal error: valueless return in non-void function".into());
                    }
                    true
                }
                StmtKind::Expr(expression) => {
                    let (v, t) = self.emit_expression(expression)?;
                    self.release(&v, &t);
                    false
                }
                StmtKind::If(condition, then_body, else_body) => {
                    self.emit_if(condition, then_body, else_body, return_type)?
                }
                StmtKind::While(condition, body) => {
                    self.emit_while(condition, body, return_type)?
                }
                StmtKind::Break => {
                    let target = self
                        .break_targets
                        .last()
                        .ok_or_else(|| "internal error: break outside loop".to_string())?
                        .clone();
                    let _ = writeln!(self.output, "    jmp {target}");
                    true
                }
                StmtKind::Continue => {
                    let target = self
                        .continue_targets
                        .last()
                        .ok_or_else(|| "internal error: continue outside loop".to_string())?
                        .clone();
                    let _ = writeln!(self.output, "    jmp {target}");
                    true
                }
            };
            if terminated {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn emit_while(
        &mut self,
        condition: &Expr,
        body: &[Stmt],
        return_type: &Type,
    ) -> Result<bool, String> {
        let start = self.fresh_label("while_start");
        let loop_body = self.fresh_label("while_body");
        let end = self.fresh_label("while_end");
        let _ = writeln!(self.output, "    jmp {start}");
        let _ = writeln!(self.output, "{start}");
        let (condition, _) = self.emit_expression(condition)?;
        let _ = writeln!(self.output, "    jnz {condition}, {loop_body}, {end}");
        let _ = writeln!(self.output, "{loop_body}");
        self.break_targets.push(end.clone());
        self.continue_targets.push(start.clone());
        let terminated = self.emit_statements(body, return_type)?;
        self.break_targets.pop();
        self.continue_targets.pop();
        if !terminated {
            let _ = writeln!(self.output, "    jmp {start}");
        }
        let _ = writeln!(self.output, "{end}");
        Ok(false)
    }

    fn emit_if(
        &mut self,
        condition: &Expr,
        yes: &[Stmt],
        no: &[Stmt],
        return_type: &Type,
    ) -> Result<bool, String> {
        let (condition, _) = self.emit_expression(condition)?;
        let yes_label = self.fresh_label("if_yes");
        let join_label = self.fresh_label("if_end");
        let no_label = if no.is_empty() {
            join_label.clone()
        } else {
            self.fresh_label("if_no")
        };
        let _ = writeln!(self.output, "    jnz {condition}, {yes_label}, {no_label}");
        let _ = writeln!(self.output, "{yes_label}");
        let yes_terminated = self.emit_statements(yes, return_type)?;
        if !yes_terminated {
            let _ = writeln!(self.output, "    jmp {join_label}");
        }
        if !no.is_empty() {
            let _ = writeln!(self.output, "{no_label}");
            let no_terminated = self.emit_statements(no, return_type)?;
            if !no_terminated {
                let _ = writeln!(self.output, "    jmp {join_label}");
            }
            if yes_terminated && no_terminated {
                return Ok(true);
            }
        } else {
            let _ = writeln!(self.output, "{join_label}");
            return Ok(false);
        }
        let _ = writeln!(self.output, "{join_label}");
        Ok(false)
    }

    fn field_address(
        &mut self,
        object: &Expr,
        field: &str,
    ) -> Result<(String, Type, String, Type), String> {
        let (base, Type::Class(name)) = self.emit_expression(object)? else {
            return Err("invalid receiver".into());
        };
        let info = &self.checked.classes[&canonical(&name)].fields[field];
        let addr = self.fresh_temp();
        writeln!(self.output, "    {addr} =l add {base}, {}", info.offset).unwrap();
        Ok((addr, info.ty.clone(), base, Type::Class(name)))
    }

    fn emit_call(
        &mut self,
        id: usize,
        receiver: Option<String>,
        args: &[Expr],
    ) -> Result<(String, Type), String> {
        let sig = &self.program.functions[id];
        let mut values = Vec::new();
        if let Some(obj) = receiver {
            values.push(format!("l {obj}"));
        }
        for arg in args {
            let (v, t) = self.emit_expression(arg)?;
            values.push(format!("{} {v}", t.qbe()));
        }
        let call = format!("call $phc_fn_{id}({})", values.join(", "));
        if sig.return_type == Type::Void {
            writeln!(self.output, "    {call}").unwrap();
            Ok((String::new(), Type::Void))
        } else {
            let tmp = self.fresh_temp();
            writeln!(self.output, "    {tmp} ={} {call}", sig.return_type.qbe()).unwrap();
            Ok((tmp, sig.return_type.clone()))
        }
    }

    fn literal(&mut self, text: &str) -> String {
        self.instruction("l", format!("add $phc_str_{}, 8", self.string_ids[text]))
    }
    fn emit_expression(&mut self, expression: &Expr) -> Result<(String, Type), String> {
        match &expression.kind {
            ExprKind::Integer(value) => Ok((value.to_string(), Type::Int)),
            ExprKind::Bool(value) => Ok((if *value { "1" } else { "0" }.into(), Type::Bool)),
            ExprKind::String(value) => Ok((self.literal(value), Type::String)),
            ExprKind::Interpolated(parts) => {
                let mut chunks = Vec::new();
                let mut owned = Vec::new();
                for part in parts {
                    let next = match part {
                        StringPart::Text(text) => self.literal(text),
                        StringPart::Variable(name) => {
                            let ty = &self.locals[name];
                            let v = self.instruction(
                                ty.qbe(),
                                format!("load{} {}", ty.qbe(), self.slots[name]),
                            );
                            let text = self.scalar_string(&v, ty.clone());
                            if *ty == Type::Int {
                                owned.push(text.clone());
                            }
                            text
                        }
                    };
                    chunks.push(next);
                }
                let result = self.join_strings(&chunks);
                for v in owned {
                    self.release(&v, &Type::String);
                }
                Ok((result, Type::String))
            }
            ExprKind::Array(values) => {
                let array = self.managed(24);
                let n = values.len();
                let ty = expression.ty.get().unwrap().clone();
                let width = if ty.array_element() == Some(Type::Bool) {
                    4
                } else {
                    8
                };
                let data = self.allocate(n * width);
                writeln!(self.output, "    storel {data}, {array}").unwrap();
                for off in [8, 16] {
                    let addr = self.instruction("l", format!("add {array}, {off}"));
                    writeln!(self.output, "    storel {n}, {addr}").unwrap();
                }
                for (i, item) in values.iter().enumerate() {
                    let (value, t) = self.emit_expression(item)?;
                    let addr = self.instruction("l", format!("add {data}, {}", i * width));
                    writeln!(self.output, "    store{} {value}, {addr}", t.qbe()).unwrap();
                }
                Ok((array, ty))
            }
            ExprKind::Variable(name) => {
                let ty = self
                    .locals
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing type for '${name}'"))?
                    .clone();
                let slot = self
                    .slots
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing slot for '${name}'"))?
                    .clone();
                let temp = self.fresh_temp();
                let _ = writeln!(
                    self.output,
                    "    {temp} ={} load{} {slot}",
                    ty.qbe(),
                    ty.qbe()
                );
                self.retain(&temp, &ty);
                Ok((temp, ty))
            }
            ExprKind::Count(value) => {
                let (array, t) = self.emit_expression(value)?;
                let len = self.length(&array);
                self.release(&array, &t);
                Ok((len, Type::Int))
            }
            ExprKind::Index(name, index) => {
                let array_type = self
                    .locals
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing array type for '${name}'"))?
                    .clone();
                let element_type = array_type
                    .array_element()
                    .ok_or_else(|| format!("internal error: '${name}' is not an array"))?;
                let array = self.instruction("l", format!("loadl {}", self.slots[name]));
                let (index, _) = self.emit_expression(index)?;
                let addr = self.element(&array, Some(&index), &element_type);
                let temp = self.fresh_temp();
                writeln!(
                    self.output,
                    "    {temp} ={} load{} {addr}",
                    element_type.qbe(),
                    element_type.qbe()
                )
                .unwrap();
                self.retain(&temp, &element_type);
                Ok((temp, element_type))
            }
            ExprKind::Call(_, args) => {
                self.emit_call(*expression.callee.get().unwrap(), None, args)
            }
            ExprKind::Append(_) => Err("cannot read an append target".into()),
            ExprKind::New(name, args) => {
                let class = &self.checked.classes[&canonical(name)];
                let obj = self.managed(class.field_count.max(1) * 8);
                if let Some(&id) = expression.callee.get() {
                    self.retain(&obj, &Type::Class(name.clone()));
                    self.emit_call(id, Some(obj.clone()), args)?;
                }
                Ok((obj, Type::Class(name.clone())))
            }
            ExprKind::Property(object, field) => {
                let (addr, ty, base, owner) = self.field_address(object, field)?;
                let tmp = self.fresh_temp();
                writeln!(
                    self.output,
                    "    {tmp} ={} load{} {addr}",
                    ty.qbe(),
                    ty.qbe()
                )
                .unwrap();
                self.retain(&tmp, &ty);
                self.release(&base, &owner);
                Ok((tmp, ty))
            }
            ExprKind::MethodCall(object, _, args) => {
                let (obj, Type::Class(_)) = self.emit_expression(object)? else {
                    return Err("invalid receiver".into());
                };
                self.emit_call(*expression.callee.get().unwrap(), Some(obj), args)
            }
            ExprKind::Unary(operator, operand) => {
                let (value, _) = self.emit_expression(operand)?;
                let temp = self.fresh_temp();
                match operator {
                    UnaryOp::Negate => {
                        let _ = writeln!(self.output, "    {temp} =l sub 0, {value}");
                        Ok((temp, Type::Int))
                    }
                    UnaryOp::Not => {
                        let _ = writeln!(self.output, "    {temp} =w ceqw {value}, 0");
                        Ok((temp, Type::Bool))
                    }
                }
            }
            ExprKind::Binary(left, operator, right) => {
                let (left, _) = self.emit_expression(left)?;
                let (right, _) = self.emit_expression(right)?;
                let temp = self.fresh_temp();
                match operator {
                    BinaryOp::Add => {
                        let _ = writeln!(self.output, "    {temp} =l add {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Subtract => {
                        let _ = writeln!(self.output, "    {temp} =l sub {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Multiply => {
                        let _ = writeln!(self.output, "    {temp} =l mul {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Divide => {
                        let valid = self.instruction("w", format!("cnel {right}, 0"));
                        self.guard(valid, "division");
                        let a = self.instruction("w", format!("cnel {left}, -9223372036854775808"));
                        let b = self.instruction("w", format!("cnel {right}, -1"));
                        let valid = self.instruction("w", format!("or {a}, {b}"));
                        self.guard(valid, "overflow");
                        let _ = writeln!(self.output, "    {temp} =l div {left}, {right}");
                        Ok((temp, Type::Int))
                    }
                    BinaryOp::Equal => {
                        let _ = writeln!(self.output, "    {temp} =w ceql {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::NotEqual => {
                        let _ = writeln!(self.output, "    {temp} =w cnel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::Less => {
                        let _ = writeln!(self.output, "    {temp} =w csltl {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::LessEqual => {
                        let _ = writeln!(self.output, "    {temp} =w cslel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::Greater => {
                        let _ = writeln!(self.output, "    {temp} =w csgtl {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                    BinaryOp::GreaterEqual => {
                        let _ = writeln!(self.output, "    {temp} =w csgel {left}, {right}");
                        Ok((temp, Type::Bool))
                    }
                }
            }
        }
    }
}
