use crate::hir::{Exit, Hir};
mod layout;
mod maps;
mod operators;
mod ownership;
const ERRORS: &[(&str, &str)] = &[
    ("missing", "map key not found"),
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
    hir: Hir<'a>,
    stack: BTreeMap<String, usize>,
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
        hir: Hir::lower(checked),
        stack: BTreeMap::new(),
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
            StmtKind::For(i, c, s, b) => {
                collect_strings(i, result);
                collect_expr_strings(c, result);
                collect_strings(s, result);
                collect_strings(b, result);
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
        ExprKind::Match(x, arms, d) => {
            collect_expr_strings(x, result);
            for (keys, value) in arms {
                for k in keys {
                    collect_expr_strings(k, result);
                }
                collect_expr_strings(value, result);
            }
            collect_expr_strings(d, result);
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_strings(k, result);
                collect_expr_strings(v, result);
            }
        }
        ExprKind::Lookup(left, right) | ExprKind::Binary(left, _, right) => {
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

    fn allocate_slots(&mut self, id: usize, body: &[Stmt]) {
        self.slots.clear();
        for (i, (name, _)) in self.hir.locals(id).enumerate() {
            self.slots.insert(name.to_owned(), format!("%slot{i}"));
        }
        self.stack = crate::escape::candidates(self.program, body);
    }
    fn emit_function(&mut self, index: usize, function: &Function) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.function_locals[index];
        self.allocate_slots(index, &function.body);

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
        self.emit_body(index)?;
        self.output.push_str("}\n\n");
        Ok(())
    }

    fn emit_main(&mut self) -> Result<(), String> {
        self.temp = 0;
        self.label = 0;
        self.locals = &self.checked.main_locals;
        self.allocate_slots(self.program.functions.len(), &self.program.statements);
        self.output
            .push_str("export function w $main() {\n@start\n");
        for slot in self.slots.values() {
            let _ = writeln!(self.output, "    {slot} =l alloc8 8\n    storel 0, {slot}");
        }
        self.emit_body(self.program.functions.len())?;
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

    fn emit_body(&mut self, index: usize) -> Result<(), String> {
        writeln!(self.output, "    jmp @bb0").unwrap();
        for id in 0..self.hir.bodies[index].blocks.len() {
            writeln!(self.output, "@bb{id}").unwrap();
            for j in 0..self.hir.bodies[index].blocks[id].statements.len() {
                let stmt = self.hir.bodies[index].blocks[id].statements[j];
                self.simple(stmt)?;
            }
            match self.hir.bodies[index].blocks[id].exit {
                Exit::Jump(to) => writeln!(self.output, "    jmp @bb{to}").unwrap(),
                Exit::Branch(c, a, b) => {
                    let (v, _) = self.emit_expression(c)?;
                    writeln!(self.output, "    jnz {v}, @bb{a}, @bb{b}").unwrap();
                }
                Exit::Return(Some(e)) => {
                    let (v, _) = self.emit_expression(e)?;
                    self.cleanup();
                    writeln!(self.output, "    ret {v}").unwrap();
                }
                Exit::Return(None) | Exit::End => {
                    self.cleanup();
                    self.output
                        .push_str(if index == self.program.functions.len() {
                            "    ret 0\n"
                        } else if self.program.functions[index].return_type == Type::Void {
                            "    ret\n"
                        } else {
                            "    hlt\n"
                        });
                }
            }
        }
        Ok(())
    }
    fn simple(&mut self, statement: &Stmt) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Assign(name, expression) => {
                let (value, ty) = if let Some(bytes) = self.stack.get(name)
                    && let ExprKind::New(class, args) = &expression.kind
                {
                    let header = self.instruction("l", format!("alloc8 {}", bytes + 8));
                    writeln!(self.output, "    storel -1, {header}").unwrap();
                    let obj = self.instruction("l", format!("add {header}, 8"));
                    if let Some(id) = expression.callee.get() {
                        self.emit_call(*id, Some(obj.clone()), args)?;
                    }
                    (obj, Type::Class(class.clone()))
                } else {
                    self.emit_expression(expression)?
                };
                let slot = self
                    .slots
                    .get(name)
                    .ok_or_else(|| format!("internal error: missing slot for '${name}'"))?
                    .clone();
                self.clear(&slot, &ty);
                let _ = writeln!(self.output, "    store{} {value}, {slot}", ty.qbe());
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
                if matches!(array_type, Type::Map(_)) {
                    self.map_set(&array, idx.as_ref().unwrap(), &value, &element_type);
                    return Ok(());
                }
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
            }
            StmtKind::PropertyAssign(object, field, rhs) => {
                let (addr, ty, base, owner) = self.field_address(object, field)?;
                let (value, _) = self.emit_expression(rhs)?;
                self.clear(&addr, &ty);
                writeln!(self.output, "    store{} {value}, {addr}", ty.qbe()).unwrap();
                self.release(&base, &owner);
            }
            StmtKind::Echo(expressions) => {
                for expression in expressions {
                    if let ExprKind::Variable(n) = &expression.kind
                        && self.locals[n] == Type::String
                    {
                        let v = self.instruction("l", format!("loadl {}", self.slots[n]));
                        self.emit_echo(&v, Type::String);
                    } else {
                        let (value, ty) = self.emit_expression(expression)?;
                        self.emit_echo(&value, ty.clone());
                        self.release(&value, &ty);
                    }
                }
            }
            StmtKind::Expr(expression) => {
                let (v, t) = self.emit_expression(expression)?;
                self.release(&v, &t);
            }
            _ => unreachable!("control flow already lowered"),
        }
        Ok(())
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
        let (v, t) = self.raw_expression(expression)?;
        if let Some(out) = expression.ty.get() {
            Ok(self.widen(v, t, out))
        } else {
            Ok((v, t))
        }
    }
    fn widen(&mut self, v: String, t: Type, out: &Type) -> (String, Type) {
        if matches!(out, Type::Nullable(_)) && &t != out {
            if matches!(t, Type::Bool | Type::Int | Type::Enum(_)) {
                let ptr = self.managed(8);
                writeln!(self.output, "    store{} {v}, {ptr}", t.qbe()).unwrap();
                return (ptr, out.clone());
            }
            return (v, out.clone());
        }
        (v, t)
    }
    fn raw_expression(&mut self, expression: &Expr) -> Result<(String, Type), String> {
        match &expression.kind {
            ExprKind::Generic(..) => unreachable!("unspecialized expression"),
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
            ExprKind::EnumCase(name, case) => {
                let ordinal = self.program.enums[name]
                    .iter()
                    .position(|v| v == case)
                    .unwrap();
                Ok((ordinal.to_string(), Type::Enum(name.clone())))
            }
            ExprKind::Map(entries) => {
                let ty = expression.ty.get().unwrap().clone();
                let map = self.map_new();
                for (key, value) in entries {
                    let (k, _) = self.emit_expression(key)?;
                    let (v, t) = self.emit_expression(value)?;
                    self.map_set(&map, &k, &v, &t);
                }
                Ok((map, ty))
            }
            ExprKind::Array(values) => {
                let ty = match expression.ty.get().unwrap() {
                    Type::Nullable(t) => *t.clone(),
                    t => t.clone(),
                };
                if matches!(ty, Type::Map(_)) {
                    return Ok((self.map_new(), ty));
                }
                let array = self.managed(24);
                let n = values.len();
                let width = if ty.array_element() == Some(Type::Bool) {
                    4
                } else {
                    8
                };
                let data = self.allocate(n.max(1) * width);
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
            ExprKind::Index(_, index) | ExprKind::Lookup(_, index) => {
                let (array, ty, owned) = match &expression.kind {
                    ExprKind::Index(n, _) => (
                        self.instruction("l", format!("loadl {}", self.slots[n])),
                        self.locals[n].clone(),
                        false,
                    ),
                    ExprKind::Lookup(base, _) => {
                        let (v, t) = self.emit_expression(base)?;
                        (v, t, true)
                    }
                    _ => unreachable!(),
                };
                let element = ty.array_element().unwrap();
                let (key, _) = self.emit_expression(index)?;
                let value = if matches!(ty, Type::Map(_)) {
                    self.map_get(&array, &key, &element)
                } else {
                    let addr = self.element(&array, Some(&key), &element);
                    let v =
                        self.instruction(element.qbe(), format!("load{} {addr}", element.qbe()));
                    self.retain(&v, &element);
                    v
                };
                if owned {
                    self.release(&array, &ty);
                }
                Ok((value, element))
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
                let (obj, ty) = self.emit_expression(object)?;
                if !matches!(ty, Type::Class(_) | Type::Interface(..)) {
                    return Err("invalid receiver".into());
                }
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
            ExprKind::Binary(left, operator, right) => self.binary(left, *operator, right),
            ExprKind::Null => Ok(("0".into(), Type::Null)),
            ExprKind::Constant(_) => unreachable!("resolved before checking"),
            ExprKind::Match(x, arms, default) => {
                let (v, t) = self.emit_expression(x)?;
                let result = self.fresh_temp();
                let done = self.fresh_label("match_end");
                let out = expression.ty.get().unwrap();
                for (patterns, value) in arms {
                    let hit = self.fresh_label("hit");
                    let next = self.fresh_label("next_arm");
                    for pat in patterns {
                        let (p, pt) = self.emit_expression(pat)?;
                        let eq = self.equal(&v, &t, &p, &pt);
                        self.release(&p, &pt);
                        let miss = self.fresh_label("miss");
                        writeln!(self.output, "    jnz {eq}, {hit}, {miss}\n{miss}").unwrap();
                    }
                    writeln!(self.output, "    jmp {next}\n{hit}").unwrap();
                    self.arm(value, &result, out)?;
                    writeln!(self.output, "    jmp {done}\n{next}").unwrap();
                }
                self.arm(default, &result, out)?;
                writeln!(self.output, "    jmp {done}\n{done}").unwrap();
                self.release(&v, &t);
                Ok((result, out.clone()))
            }
        }
    }
    fn arm(&mut self, e: &Expr, result: &str, out: &Type) -> Result<(), String> {
        let (v, t) = self.emit_expression(e)?;
        let (v, _) = self.widen(v, t, out);
        if *out != Type::Void {
            writeln!(self.output, "    {result} ={} copy {v}", out.qbe()).unwrap();
        }
        Ok(())
    }
}
