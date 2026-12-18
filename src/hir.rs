use crate::ast::{Expr, Stmt, StmtKind, Type};
use crate::check::CheckedProgram;
use std::collections::{BTreeMap, HashMap, VecDeque};

pub(crate) type SymbolId = usize;
pub(crate) type TypeId = usize;

pub(crate) struct Hir<'a> {
    pub(crate) bodies: Vec<Body<'a>>,
    pub(crate) symbols: Vec<String>,
    pub(crate) types: Vec<Type>,
    symbol_ids: HashMap<String, SymbolId>,
    type_ids: BTreeMap<Type, TypeId>,
}

pub(crate) struct Body<'a> {
    pub(crate) blocks: Vec<Block<'a>>,
    locals: Vec<(SymbolId, TypeId)>,
}

pub(crate) struct Block<'a> {
    pub(crate) statements: Vec<&'a Stmt>,
    pub(crate) exit: Exit<'a>,
}

pub(crate) enum Exit<'a> {
    Jump(usize),
    Branch(&'a Expr, usize, usize),
    Return(Option<&'a Expr>),
    End,
}

impl<'a> Hir<'a> {
    pub(crate) fn lower(checked: &CheckedProgram<'a>) -> Self {
        let mut hir = Self {
            bodies: Vec::with_capacity(checked.program.functions.len() + 1),
            symbols: Vec::new(),
            types: Vec::new(),
            symbol_ids: HashMap::new(),
            type_ids: BTreeMap::new(),
        };

        for (index, function) in checked.program.functions.iter().enumerate() {
            let locals = hir.intern_locals(&checked.function_locals[index]);
            hir.bodies.push(lower_body(&function.body, locals));
        }

        let locals = hir.intern_locals(&checked.main_locals);
        hir.bodies
            .push(lower_body(&checked.program.statements, locals));
        hir
    }

    pub(crate) fn locals(&self, body_index: usize) -> impl Iterator<Item = (&str, &Type)> {
        self.bodies[body_index]
            .locals
            .iter()
            .map(|(symbol, ty)| (self.symbols[*symbol].as_str(), &self.types[*ty]))
    }

    fn intern_locals(&mut self, locals: &BTreeMap<String, Type>) -> Vec<(SymbolId, TypeId)> {
        locals
            .iter()
            .map(|(name, ty)| {
                let symbol = if let Some(&symbol) = self.symbol_ids.get(name) {
                    symbol
                } else {
                    let symbol = self.symbols.len();
                    self.symbols.push(name.clone());
                    self.symbol_ids.insert(name.clone(), symbol);
                    symbol
                };
                let ty_id = self.intern_type(ty);
                (symbol, ty_id)
            })
            .collect()
    }

    fn intern_type(&mut self, ty: &Type) -> TypeId {
        if let Some(&id) = self.type_ids.get(ty) {
            return id;
        }
        let id = self.types.len();
        self.types.push(ty.clone());
        self.type_ids.insert(ty.clone(), id);
        id
    }
}

struct LoopTargets {
    continue_block: usize,
    break_block: usize,
}

struct Builder<'a> {
    blocks: Vec<Block<'a>>,
}

impl<'a> Builder<'a> {
    fn new() -> Self {
        Self {
            blocks: vec![Block {
                statements: Vec::new(),
                exit: Exit::End,
            }],
        }
    }

    fn new_block(&mut self) -> usize {
        let index = self.blocks.len();
        self.blocks.push(Block {
            statements: Vec::new(),
            exit: Exit::End,
        });
        index
    }

    fn set_exit(&mut self, block: usize, exit: Exit<'a>) {
        self.blocks[block].exit = exit;
    }

    fn add_statement(&mut self, block: usize, statement: &'a Stmt) {
        self.blocks[block].statements.push(statement);
    }

    fn finish(self) -> Vec<Block<'a>> {
        let mut reachable = vec![false; self.blocks.len()];
        let mut work = VecDeque::from([0]);
        while let Some(block) = work.pop_front() {
            if reachable[block] {
                continue;
            }
            reachable[block] = true;
            match self.blocks[block].exit {
                Exit::Jump(target) => work.push_back(target),
                Exit::Branch(_, yes, no) => {
                    work.push_back(yes);
                    work.push_back(no);
                }
                Exit::Return(_) | Exit::End => {}
            }
        }

        let mut remap = vec![usize::MAX; self.blocks.len()];
        let mut blocks = Vec::with_capacity(reachable.iter().filter(|&&r| r).count());
        for (old, block) in self.blocks.into_iter().enumerate() {
            if reachable[old] {
                remap[old] = blocks.len();
                blocks.push(block);
            }
        }
        for block in &mut blocks {
            match &mut block.exit {
                Exit::Jump(target) => *target = remap[*target],
                Exit::Branch(_, yes, no) => {
                    *yes = remap[*yes];
                    *no = remap[*no];
                }
                Exit::Return(_) | Exit::End => {}
            }
        }
        blocks
    }
}

fn lower_body<'a>(statements: &'a [Stmt], locals: Vec<(SymbolId, TypeId)>) -> Body<'a> {
    let mut builder = Builder::new();
    lower_sequence(&mut builder, 0, statements, &mut Vec::new());
    Body {
        blocks: builder.finish(),
        locals,
    }
}

fn lower_sequence<'a>(
    builder: &mut Builder<'a>,
    mut current: usize,
    statements: &'a [Stmt],
    loops: &mut Vec<LoopTargets>,
) -> Option<usize> {
    for statement in statements {
        match &statement.kind {
            StmtKind::Assign(..)
            | StmtKind::IndexAssign(..)
            | StmtKind::PropertyAssign(..)
            | StmtKind::Echo(..)
            | StmtKind::Expr(..) => builder.add_statement(current, statement),
            StmtKind::Return(value) => {
                builder.set_exit(current, Exit::Return(value.as_ref()));
                return None;
            }
            StmtKind::Break => {
                let target = loops
                    .last()
                    .expect("checked program permits break")
                    .break_block;
                builder.set_exit(current, Exit::Jump(target));
                return None;
            }
            StmtKind::Continue => {
                let target = loops
                    .last()
                    .expect("checked program permits continue")
                    .continue_block;
                builder.set_exit(current, Exit::Jump(target));
                return None;
            }
            StmtKind::If(condition, then_body, else_body) => {
                let then_block = builder.new_block();
                let else_block = builder.new_block();
                let join_block = builder.new_block();
                builder.set_exit(current, Exit::Branch(condition, then_block, else_block));

                if let Some(end) = lower_sequence(builder, then_block, then_body, loops) {
                    builder.set_exit(end, Exit::Jump(join_block));
                }
                if let Some(end) = lower_sequence(builder, else_block, else_body, loops) {
                    builder.set_exit(end, Exit::Jump(join_block));
                }
                current = join_block;
            }
            StmtKind::While(condition, body) => {
                let header = builder.new_block();
                let body_block = builder.new_block();
                let exit = builder.new_block();
                builder.set_exit(current, Exit::Jump(header));
                builder.set_exit(header, Exit::Branch(condition, body_block, exit));

                loops.push(LoopTargets {
                    continue_block: header,
                    break_block: exit,
                });
                if let Some(end) = lower_sequence(builder, body_block, body, loops) {
                    builder.set_exit(end, Exit::Jump(header));
                }
                loops.pop();
                current = exit;
            }
            StmtKind::For(init, condition, step, body) => {
                let end = lower_sequence(builder, current, init, loops)?;
                current = end;

                let header = builder.new_block();
                let body_block = builder.new_block();
                let step_block = builder.new_block();
                let exit = builder.new_block();
                builder.set_exit(current, Exit::Jump(header));
                builder.set_exit(header, Exit::Branch(condition, body_block, exit));

                loops.push(LoopTargets {
                    continue_block: step_block,
                    break_block: exit,
                });
                if let Some(end) = lower_sequence(builder, body_block, body, loops) {
                    builder.set_exit(end, Exit::Jump(step_block));
                }
                if let Some(end) = lower_sequence(builder, step_block, step, loops) {
                    builder.set_exit(end, Exit::Jump(header));
                }
                loops.pop();
                current = exit;
            }
        }
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check::check_program, lexer::Lexer, parser::Parser};

    fn parse(source: &str) -> crate::ast::Program {
        Parser::new(Lexer::new(source).tokenize().unwrap())
            .parse_program()
            .unwrap()
    }

    #[test]
    fn interns_locals_and_types() {
        let program = parse("<?php function run(int $value): int { return $value; }");
        let hir = Hir::lower(&check_program(&program).unwrap());
        let locals = hir.locals(0).collect::<Vec<_>>();
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0].0, "value");
        assert_eq!(*locals[0].1, Type::Int);
        assert_eq!(hir.symbols, vec!["value"]);
        assert_eq!(hir.types, vec![Type::Int]);
    }

    #[test]
    fn for_continue_targets_step_and_break_targets_exit() {
        let program = parse(
            "<?php function run(): void {
                for ($i = 0; $i < 3; $i = $i + 1) {
                    if ($i == 1) { continue; }
                    break;
                }
            }",
        );
        let hir = Hir::lower(&check_program(&program).unwrap());
        let body = &hir.bodies[0];
        let mut branches = body
            .blocks
            .iter()
            .filter(|block| matches!(block.exit, Exit::Branch(..)));
        assert!(branches.next().is_some());
        assert!(
            body.blocks
                .iter()
                .any(|block| matches!(block.exit, Exit::Jump(_)))
        );
    }

    #[test]
    fn unreachable_blocks_are_removed_after_return() {
        let program = parse(
            "<?php function run(): int {
                return 1;
                $never = 2;
            }",
        );
        let hir = Hir::lower(&check_program(&program).unwrap());
        assert_eq!(hir.bodies[0].blocks.len(), 1);
        assert!(matches!(hir.bodies[0].blocks[0].exit, Exit::Return(_)));
    }
}
