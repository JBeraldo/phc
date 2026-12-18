use super::*;

// All descriptors use 64-bit pointers and sizes. Strings have two words
// (data, length), arrays add a third word for capacity.
impl CodeGenerator<'_> {
    pub(super) fn instruction(&mut self, width: &str, op: String) -> String {
        let result = self.fresh_temp();
        writeln!(self.output, "    {result} ={width} {op}").unwrap();
        result
    }

    pub(super) fn guard(&mut self, valid: String, message: &str) {
        let ok = self.fresh_label("ok");
        let fail = self.fresh_label("fail");
        writeln!(
            self.output,
            "    jnz {valid}, {ok}, {fail}
{fail}
    call $write(w 2, l ${message}, l {})
    call $exit(w 1)
    hlt
{ok}",
            format!("phc: {}\n", error_message(message)).len()
        )
        .unwrap();
    }

    pub(super) fn allocate(&mut self, bytes: impl std::fmt::Display) -> String {
        let ptr = self.instruction("l", format!("call $calloc(l 1, l {bytes})"));
        let valid = self.instruction("w", format!("cnel {ptr}, 0"));
        self.guard(valid, "oom");
        ptr
    }

    pub(super) fn length(&mut self, value: &str) -> String {
        let addr = self.instruction("l", format!("add {value}, 8"));
        self.instruction("l", format!("loadl {addr}"))
    }

    pub(super) fn element(&mut self, array: &str, index: Option<&str>, ty: &Type) -> String {
        let len = self.length(array);
        let width = if *ty == Type::Bool { 4 } else { 8 };
        let idx = if let Some(i) = index {
            let valid = self.instruction("w", format!("cultl {i}, {len}"));
            self.guard(valid, "bounds");
            i
        } else {
            let cap_addr = self.instruction("l", format!("add {array}, 16"));
            let cap = self.instruction("l", format!("loadl {cap_addr}"));
            let full = self.instruction("w", format!("ceql {cap}, {len}"));
            let grow = self.fresh_label("grow");
            let ready = self.fresh_label("ready");
            writeln!(self.output, "    jnz {full}, {grow}, {ready}\n{grow}").unwrap();
            let safe = self.instruction("w", format!("cultl {cap}, 576460752303423488"));
            self.guard(safe, "oom");
            let twice = self.instruction("l", format!("mul {cap}, 2"));
            let new_cap = self.instruction("l", format!("add {twice}, 4"));
            let bytes = self.instruction("l", format!("mul {new_cap}, {width}"));
            let old = self.instruction("l", format!("loadl {array}"));
            let data = self.instruction("l", format!("call $realloc(l {old}, l {bytes})"));
            let valid = self.instruction("w", format!("cnel {data}, 0"));
            self.guard(valid, "oom");
            writeln!(self.output,"    storel {data}, {array}\n    storel {new_cap}, {cap_addr}\n    jmp {ready}\n{ready}").unwrap();
            let next = self.instruction("l", format!("add {len}, 1"));
            let addr = self.instruction("l", format!("add {array}, 8"));
            writeln!(self.output, "    storel {next}, {addr}").unwrap();
            &len
        };
        let data = self.instruction("l", format!("loadl {array}"));
        let offset = self.instruction("l", format!("mul {idx}, {width}"));
        self.instruction("l", format!("add {data}, {offset}"))
    }

    pub(super) fn scalar_string(&mut self, value: &str, ty: Type) -> String {
        match ty {
            Type::String => value.into(),
            Type::Bool => {
                let offset = self.instruction("l", format!("extuw {value}"));
                let offset = self.instruction("l", format!("mul {offset}, 16"));
                self.instruction("l", format!("add $bools, {offset}"))
            }
            Type::Int => {
                let desc = self.managed(48);
                let data = self.instruction("l", format!("add {desc}, 16"));
                let size = self.instruction(
                    "w",
                    format!("call $snprintf(l {data}, l 32, l $decimal, ..., l {value})"),
                );
                let len = self.instruction("l", format!("extuw {size}"));
                self.set_string(&desc, &data, &len);
                desc
            }
            _ => unreachable!("checked scalar"),
        }
    }

    fn set_string(&mut self, desc: &str, data: &str, len: &str) {
        let addr = self.instruction("l", format!("add {desc}, 8"));
        writeln!(
            self.output,
            "    storel {data}, {desc}\n    storel {len}, {addr}"
        )
        .unwrap();
    }

    pub(super) fn join_strings(&mut self, parts: &[String]) -> String {
        let mut total = "16".to_owned();
        let mut chunks = Vec::new();
        for part in parts {
            let len = self.length(part);
            let next = self.instruction("l", format!("add {total}, {len}"));
            let valid = self.instruction("w", format!("cugel {next}, {total}"));
            self.guard(valid, "oom");
            total = next;
            chunks.push((part, len));
        }
        let desc = self.managed(&total);
        let mut dst = self.instruction("l", format!("add {desc}, 16"));
        let size = self.instruction("l", format!("sub {total}, 16"));
        self.set_string(&desc, &dst, &size);
        for (part, len) in chunks {
            let src = self.instruction("l", format!("loadl {part}"));
            writeln!(self.output, "    call $memcpy(l {dst}, l {src}, l {len})").unwrap();
            dst = self.instruction("l", format!("add {dst}, {len}"));
        }
        desc
    }

    pub(super) fn emit_echo(&mut self, value: &str, ty: Type) {
        if ty == Type::Int {
            let n = self.instruction(
                "w",
                format!("call $dprintf(w 1, l $decimal, ..., l {value})"),
            );
            let ok = self.instruction("w", format!("csgew {n}, 0"));
            self.guard(ok, "io");
            return;
        }
        let desc = self.scalar_string(value, ty);
        let data = self.instruction("l", format!("loadl {desc}"));
        let len = self.length(&desc);
        let start = self.fresh_label("write");
        let body = self.fresh_label("output");
        let done = self.fresh_label("written");
        let advance = self.fresh_label("advance");
        let error = self.fresh_label("io_error");
        // QBE converts the cursor and remaining count to SSA at the loop header.
        writeln!(
            self.output,
            "    jmp {start}
{start}
    {start_len} =w cnel {len}, 0
    jnz {start_len}, {body}, {done}
{body}
    {n} =l call $write(w 1, l {data}, l {len})
    {ok} =w csgtl {n}, 0
    jnz {ok}, {advance}, {error}
{error}
    call $exit(w 1)
    hlt
{advance}
    {data} =l add {data}, {n}
    {len} =l sub {len}, {n}
    jmp {start}
{done}",
            start_len = format_args!("%more{}", self.label),
            n = format_args!("%written{}", self.label),
            ok = format_args!("%ok{}", self.label)
        )
        .unwrap();
    }
}
