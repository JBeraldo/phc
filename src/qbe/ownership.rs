use super::*;

// Expressions transfer one reference to their consumer, including call arguments.
// The header immediately before the payload holds -1 for immortal literals.
impl CodeGenerator<'_> {
    pub(super) fn managed(&mut self, bytes: impl std::fmt::Display) -> String {
        let size = self.instruction("l", format!("add {bytes}, 8"));
        let valid = self.instruction("w", format!("cugel {size}, 8"));
        self.guard(valid, "oom");
        let header = self.allocate(size);
        writeln!(self.output, "    storel 1, {header}").unwrap();
        self.instruction("l", format!("add {header}, 8"))
    }

    pub(super) fn retain(&mut self, value: &str, ty: &Type) {
        if ty.managed() {
            writeln!(self.output, "    call $retain(l {value})").unwrap();
        }
    }

    pub(super) fn release(&mut self, value: &str, ty: &Type) {
        if let Type::Nullable(inner) = ty
            && inner.managed()
        {
            self.release(value, inner);
            return;
        }
        if ty.managed() {
            let next = self.drops.len();
            let id = self.drops.entry(ty.clone()).or_insert(next);
            writeln!(self.output, "    call $drop{id}(l {value})").unwrap();
        }
    }

    pub(super) fn clear(&mut self, addr: &str, ty: &Type) {
        if ty.managed() {
            let old = self.instruction("l", format!("loadl {addr}"));
            self.release(&old, ty);
        }
    }

    pub(super) fn cleanup(&mut self) {
        for (name, ty) in self.locals {
            self.clear(&self.slots[name].clone(), ty);
        }
    }

    pub(super) fn emit_ownership(&mut self) {
        if !self.output.contains("call $retain") && self.drops.is_empty() {
            return;
        }
        self.output.push_str(
            "function $retain(l %p) {
@start
    %nonnull =w cnel %p, 0
    jnz %nonnull, @check, @end
@check
    %h =l sub %p, 8
    %n =l loadl %h
    %live =w cnel %n, -1
    jnz %live, @inc, @end
@inc
    %next =l add %n, 1
    storel %next, %h
@end
    ret
}
",
        );
        // Emitting an aggregate destructor can discover new element types.
        let mut id = 0;
        while id < self.drops.len() {
            let ty = self
                .drops
                .iter()
                .find(|(_, i)| **i == id)
                .unwrap()
                .0
                .clone();
            writeln!(
                self.output,
                "function $drop{id}(l %p) {{
@start
    %nonnull =w cnel %p, 0
    jnz %nonnull, @check, @end
@check
    %h =l sub %p, 8
    %n =l loadl %h
    %live =w cnel %n, -1
    jnz %live, @dec, @end
@dec
    %next =l sub %n, 1
    storel %next, %h
    %used =w cnel %next, 0
    jnz %used, @end, @destroy
@destroy"
            )
            .unwrap();
            match ty {
                Type::Class(name) | Type::Interface(_, name, _) => {
                    for field in self.checked.classes[&name].fields.values() {
                        if field.ty.managed() {
                            let addr = self.instruction("l", format!("add %p, {}", field.offset));
                            self.clear(&addr, &field.ty);
                        }
                    }
                }
                Type::Array(element) => {
                    self.output.push_str("    %data =l loadl %p\n");
                    if element.managed() {
                        self.output.push_str(
                            "    %addr =l add %p, 8
    %len =l loadl %addr
    %i =l copy 0
@loop
    %more =w cultl %i, %len
    jnz %more, @item, @free
@item
    %off =l mul %i, 8
    %slot =l add %data, %off
",
                        );
                        self.clear("%slot", &element);
                        self.output
                            .push_str("    %i =l add %i, 1\n    jmp @loop\n@free\n");
                    }
                    self.output.push_str("    call $free(l %data)\n");
                }
                Type::Map(element) => {
                    let key_id = self.drops.len();
                    let key_id = *self.drops.entry(Type::String).or_insert(key_id);
                    self.output.push_str(
                        "    %data =l loadl %p\n\
                         %len_addr =l add %p, 8\n\
                         %len =l loadl %len_addr\n\
                         %i =l copy 0\n\
                         @map_loop\n\
                         %more =w cultl %i, %len\n\
                         jnz %more, @map_item, @map_free\n\
                         @map_item\n\
                         %off =l mul %i, 16\n\
                         %entry =l add %data, %off\n\
                         %key =l loadl %entry\n",
                    );
                    writeln!(self.output, "    call $drop{key_id}(l %key)").unwrap();
                    if element.managed() {
                        self.output.push_str(
                            "    %value_addr =l add %entry, 8\n\
                             %value =l loadl %value_addr\n",
                        );
                        self.release("%value", &element);
                    }
                    self.output.push_str(
                        "    %i =l add %i, 1\n\
                         jmp @map_loop\n\
                         @map_free\n\
                         call $free(l %data)\n",
                    );
                }
                Type::String | Type::Nullable(_) => (),
                _ => unreachable!(),
            }
            self.output
                .push_str("    call $free(l %h)\n@end\n    ret\n}\n");
            id += 1;
        }
    }
}
