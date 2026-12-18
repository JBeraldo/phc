use super::*;

impl CodeGenerator<'_> {
    pub(super) fn map_new(&mut self) -> String {
        let map = self.managed(24);
        let data = self.allocate(64);
        writeln!(self.output, "    storel {data}, {map}").unwrap();
        let len = self.instruction("l", format!("add {map}, 8"));
        let cap = self.instruction("l", format!("add {map}, 16"));
        writeln!(self.output, "    storel 0, {len}\n    storel 4, {cap}").unwrap();
        map
    }

    pub(super) fn map_set(&mut self, map: &str, key: &str, value: &str, ty: &Type) {
        let len_addr = self.instruction("l", format!("add {map}, 8"));
        let len = self.instruction("l", format!("loadl {len_addr}"));
        let cap_addr = self.instruction("l", format!("add {map}, 16"));
        let cap = self.instruction("l", format!("loadl {cap_addr}"));
        let full = self.instruction("w", format!("ceql {len}, {cap}"));
        let grow = self.fresh_label("map_grow");
        let search = self.fresh_label("map_search");
        let ready = self.fresh_label("map_ready");
        writeln!(self.output, "    jnz {full}, {grow}, {search}\n{grow}").unwrap();
        let safe = self.instruction("w", format!("cultl {cap}, 288230376151711744"));
        self.guard(safe, "oom");
        let twice = self.instruction("l", format!("mul {cap}, 2"));
        let new_cap = self.instruction("l", format!("add {twice}, 4"));
        let bytes = self.instruction("l", format!("mul {new_cap}, 16"));
        let old = self.instruction("l", format!("loadl {map}"));
        let data = self.instruction("l", format!("call $realloc(l {old}, l {bytes})"));
        let valid = self.instruction("w", format!("cnel {data}, 0"));
        self.guard(valid, "oom");
        writeln!(
            self.output,
            "    storel {data}, {map}\n    storel {new_cap}, {cap_addr}\n    jmp {search}\n{search}"
        )
        .unwrap();

        let index = self.instruction("l", "copy 0".into());
        let loop_label = self.fresh_label("map_loop");
        let check = self.fresh_label("map_check");
        let insert = self.fresh_label("map_insert");
        let replace = self.fresh_label("map_replace");
        let next = self.fresh_label("map_next");
        writeln!(self.output, "    jmp {loop_label}\n{loop_label}").unwrap();
        let more = self.instruction("w", format!("cultl {index}, {len}"));
        writeln!(self.output, "    jnz {more}, {check}, {insert}\n{check}").unwrap();
        let data = self.instruction("l", format!("loadl {map}"));
        let offset = self.instruction("l", format!("mul {index}, 16"));
        let entry = self.instruction("l", format!("add {data}, {offset}"));
        let old_key = self.instruction("l", format!("loadl {entry}"));
        let equal = self.equal(&old_key, &Type::String, key, &Type::String);
        writeln!(self.output, "    jnz {equal}, {replace}, {next}\n{next}").unwrap();
        writeln!(self.output, "    {index} =l add {index}, 1").unwrap();
        writeln!(self.output, "    jmp {loop_label}\n{replace}").unwrap();

        let old_value_addr = self.instruction("l", format!("add {entry}, 8"));
        let old_value = self.instruction(ty.qbe(), format!("load{} {old_value_addr}", ty.qbe()));
        self.release(&old_value, ty);
        writeln!(
            self.output,
            "    store{} {value}, {old_value_addr}",
            ty.qbe()
        )
        .unwrap();
        self.release(key, &Type::String);
        writeln!(self.output, "    jmp {ready}\n{insert}").unwrap();
        let data = self.instruction("l", format!("loadl {map}"));
        let offset = self.instruction("l", format!("mul {len}, 16"));
        let entry = self.instruction("l", format!("add {data}, {offset}"));
        let value_addr = self.instruction("l", format!("add {entry}, 8"));
        writeln!(
            self.output,
            "    storel {key}, {entry}\n    store{} {value}, {value_addr}",
            ty.qbe()
        )
        .unwrap();
        let new_len = self.instruction("l", format!("add {len}, 1"));
        writeln!(self.output, "    storel {new_len}, {len_addr}\n{ready}").unwrap();
    }

    pub(super) fn map_get(&mut self, map: &str, key: &str, ty: &Type) -> String {
        let len_addr = self.instruction("l", format!("add {map}, 8"));
        let len = self.instruction("l", format!("loadl {len_addr}"));
        let data = self.instruction("l", format!("loadl {map}"));
        let index = self.instruction("l", "copy 0".into());

        let loop_label = self.fresh_label("map_get_loop");
        let check = self.fresh_label("map_get_check");
        let next = self.fresh_label("map_get_next");
        let found = self.fresh_label("map_get_found");
        let done = self.fresh_label("map_get_done");
        let missing = self.fresh_label("map_get_missing");
        writeln!(self.output, "    jmp {loop_label}\n{loop_label}").unwrap();
        let more = self.instruction("w", format!("cultl {index}, {len}"));
        writeln!(self.output, "    jnz {more}, {check}, {missing}\n{check}").unwrap();
        let offset = self.instruction("l", format!("mul {index}, 16"));
        let entry = self.instruction("l", format!("add {data}, {offset}"));
        let stored_key = self.instruction("l", format!("loadl {entry}"));
        let equal = self.equal(&stored_key, &Type::String, key, &Type::String);
        writeln!(self.output, "    jnz {equal}, {found}, {next}\n{next}").unwrap();
        writeln!(self.output, "    {index} =l add {index}, 1").unwrap();
        writeln!(self.output, "    jmp {loop_label}\n{found}").unwrap();
        let value_addr = self.instruction("l", format!("add {entry}, 8"));
        let value = self.instruction(ty.qbe(), format!("load{} {value_addr}", ty.qbe()));
        self.retain(&value, ty);

        self.release(key, &Type::String);
        writeln!(self.output, "    jmp {done}\n{missing}").unwrap();
        self.release(key, &Type::String);
        self.guard("0".into(), "missing");
        writeln!(self.output, "    hlt\n{done}").unwrap();
        value
    }
}
