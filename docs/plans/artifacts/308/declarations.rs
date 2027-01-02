// SPDX-License-Identifier: MIT OR Apache-2.0
//! Parse one Git blob. Report only declared functions, excluding test and bench items.
use nova_codegen::ast::{ContractKind, Expr, ExprKind, FnBody, Item, Stmt};
use std::io::{self, Read};

fn is_assert(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Call { func, .. }
        if matches!(&func.kind, ExprKind::Ident(name) if name == "assert"))
}

fn main() {
    let mut src = String::new();
    io::stdin().read_to_string(&mut src).unwrap();
    let module = nova_codegen::parser::parse(&src).unwrap_or_else(|error| {
        eprintln!("{}", error.message);
        std::process::exit(2)
    });
    let mut counts = [0usize; 12];
    for item in module.items {
        let Item::Fn(f) = item else { continue };
        counts[0] += 1;
        let mut pre = 0;
        for c in &f.contracts {
            match c.kind {
                ContractKind::Requires => pre += 1,
                ContractKind::Ensures => counts[4] += 1,
                ContractKind::EnsuresFail => counts[5] += 1,
            }
            counts[6] += usize::from(c.debug_only);
            counts[7] += usize::from(c.message.is_some());
        }
        counts[1] += pre;
        counts[2] += usize::from(pre > 0);
        counts[3] += usize::from(pre > 1);
        let entry = match &f.body {
            FnBody::Expr(e) => is_assert(e),
            FnBody::Block(b) => match b.stmts.first() {
                Some(Stmt::Expr(e)) => is_assert(e),
                None => b.trailing.as_deref().is_some_and(is_assert),
                _ => false,
            },
            FnBody::External => false,
        };
        if let FnBody::Block(b) = &f.body {
            let prefix = b
                .stmts
                .iter()
                .take_while(|stmt| matches!(stmt, Stmt::Let(binding) if !binding.mutable))
                .count();
            if prefix > 0 {
                let next = match b.stmts.get(prefix) {
                    Some(Stmt::Expr(e)) => Some(e),
                    None => b.trailing.as_deref(),
                    _ => None,
                };
                if next.is_some_and(is_assert) {
                    if let Some(path) = std::env::args().nth(1) {
                        let line = 1 + src[..f.span.start as usize].matches('\n').count();
                        eprintln!("{path} {line} {} requires={pre}", f.name);
                    }
                    counts[10] += 1;
                    counts[11] += usize::from(pre > 0);
                }
            }
        }
        counts[8] += usize::from(entry);
        counts[9] += usize::from(entry && pre > 0);
    }
    for n in counts {
        print!("{n} ");
    }
}
