//! D188 and D432 ownership transfer at calls, bindings and return leaves.
use super::*;

/// 221.1 №2595: one record literal being emitted, a frame of
/// `record_lit_transfers`. D432 (registry 221.1 №2039): a consume field
/// initialised from a binding moves it when the receiving record is built
/// SUCCESSFULLY, on the path that was TAKEN. Until then the source keeps
/// its auto-cleanup.
pub(super) struct RecordLitTransfer {
    /// The leaves of the consume fields' values: a record literal or a
    /// binding (bare `Ident`) in VALUE position, directly or through
    /// `if` / `if let` / `match` / a block. Id -> the C marker that says
    /// "this leaf built the value".
    leaves: std::collections::HashMap<crate::ast::ExprId, Option<String>>,
    /// Defer-scope depth when the literal began. A binding in a scope under
    /// this index was declared before the literal: its flag outlives it.
    depth: usize,
    /// Index in `record_lit_transfers` of the ROOT literal: the outermost
    /// one whose completion the moved flags wait for. A literal that is the
    /// value of an outer literal's consume field belongs to that outer
    /// literal's root; any other literal is its own root.
    root: usize,
    /// The markers of this root and of every literal under it, declared at
    /// the root's begin, before its field values, and read at its end.
    /// Handed out in emission order (`marker_next`).
    markers: Vec<String>,
    marker_next: usize,
    /// Root only: the holders for the bindings declared INSIDE the blocks of
    /// the fields' values (`record_lit_rehome`). A pointer binding takes the
    /// first free name of `ptr_hoists`, a value-record one the free holder of
    /// its own type in `val_hoists` `(holder, C type, type name)`: holders
    /// are exchanged, never matched to a binding by position.
    ptr_hoists: Vec<String>,
    val_hoists: Vec<(String, String, String)>,
    /// One per holder -- `ptr_hoists` first, then `val_hoists`.
    taken: Vec<bool>,
    /// Bindings moved on every path: (C cleanup flag, defer-scope index).
    moved: Vec<(String, usize)>,
    /// Bindings moved by ONE path only: (C condition, flags). A path of
    /// an inner literal is its marker; joined with the outer leaf's
    /// marker when it moves up.
    paths: Vec<(String, Vec<(String, usize)>)>,
    /// Root only, and only with a holder to guard: the literal's own guard.
    /// `None` for a literal under a root, and for a root with no holder.
    guard: Option<RecordLitGuard>,
}

/// №2595: the guard of a root record literal. A block's landing pads are
/// emitted by `enter_defer_scope` BEFORE the block's statements, so an entry
/// added later is invisible to them (form X2: the holder was cleaned on the
/// normal exit, never on a throw). The literal that re-homes a resource
/// guards it itself: a fail frame and an interrupt frame pushed before its
/// first field value and popped after its last, a scope of `defer_scopes`
/// between the two (an early exit leaves it through the common walk), and
/// the landing code written at the END of the literal, reached by `goto` --
/// there every re-homed binding's type is known. The fields are evaluated
/// as before, in their order; the guard changes no value.
struct RecordLitGuard {
    /// From `defer_block_counter`: names the frames, the flags, the labels.
    block_id: usize,
    /// The guard's index in `defer_scopes` (`RecordLitTransfer::depth`).
    scope: usize,
}

impl CEmitter {
    /// Plan 201 (D188-амендмент v3, non-consume-position fix, 2026-07-13):
    /// consume-параметр индексы ВЫЗОВА `e` (`e.id` — resolved-callee key) —
    /// зеркалит checker's `call_consume_idxs` (types/mod.rs) для disarm-
    /// детекции: НЕ каждое вхождение guarded-имени АРГУМЕНТОМ вызова —
    /// санкционированный вынос, ТОЛЬКО consume-параметр позиция (receiver
    /// НИКОГДА не консьюм-позиция здесь — consume-receiver-метод на
    /// guarded-имени уже поймана checker'ом как `E_CONSUME_BLOCK_MOVE_OUT`
    /// через `mark_consumed`/`guard_violations`, этот EXPR никогда не
    /// доходит до codegen). Overload-aware: если checker резолвнул
    /// конкретный callee для ЭТОГО call-site (`resolved_callees[e.id]`) —
    /// использует ЕГО `param_modes` (точно, как основной dispatch-путь,
    /// U.4.3 c2.2); иначе — последняя зарегистрированная сигнатура (нет
    /// overload'а по этому ключу → нет неоднозначности).
    fn call_consume_arg_idxs(
        &self,
        e: &Expr,
        func_kind: &ExprKind,
    ) -> std::collections::HashSet<usize> {
        let mut out = std::collections::HashSet::new();
        // №548: `Ok(x)`/`Err(x)`/`Some(x)` are built-in Result/Option variant
        // constructors handled as codegen intrinsics (see the many `name ==
        // "Ok"` special cases elsewhere in this file) — they never go
        // through ordinary function-call resolution, so they are never
        // registered in `self.method_overloads`, and the lookup below always
        // missed them (`out` stayed empty). That silently told
        // `collect_reconsume_occurrences_rec` that `Ok(stream)`'s argument is
        // NOT a consume position, so `return Ok(stream)` out of a
        // `consume stream { … }` block never disarmed `stream`'s scope-exit
        // cleanup — the generated C still called `..._consume_cleanup` on
        // `stream` right after copying it (by value) into the `Ok` payload,
        // closing the linear resource the caller was just handed. Their sole
        // positional argument is ALWAYS moved (there is no non-consuming
        // constructor form), so index 0 is unconditionally a consume
        // position — mirrors the intrinsic handling everywhere else in this
        // file instead of relying on `method_overloads`, which structurally
        // cannot see intrinsics. Root-caused via `socks5_connect`'s `return
        // Ok(stream)` (nova-socks `src/socks5.nv:417`) closing the SOCKS5
        // tunnel out from under `examples/flagship/http_proxy_chain`
        // immediately after the handshake — registry №548.
        if let ExprKind::Ident(fname) = func_kind {
            if fname == "Ok" || fname == "Err" || fname == "Some" {
                if let ExprKind::Call { args, .. } = &e.kind {
                    if args.len() == 1 {
                        out.insert(0);
                        return out;
                    }
                }
            }
        }
        if let ExprKind::Path(path) = func_kind {
            if let Some(idxs) = self.decl_consume_modes.effects.positions(path) {
                return idxs.iter().copied().collect();
            }
        }
        let key: Option<(String, String)> = match func_kind {
            ExprKind::Member { obj, name: method } => {
                if let ExprKind::Ident(recv) = &obj.kind {
                    self.var_types.get(recv).map(|ty| {
                        let bare = self.debt_strip_nova_trim_start(ty);
                        let bare = bare.strip_prefix("NovaValue_")
                            .map(|s| s.to_string()).unwrap_or(bare);
                        (bare, method.clone())
                    })
                } else {
                    None
                }
            }
            ExprKind::Ident(fname) => Some((String::new(), fname.clone())),
            ExprKind::Path(parts) if parts.len() == 2 => {
                Some((parts[0].clone(), parts[1].clone()))
            }
            ExprKind::Path(parts) => parts.last().map(|last| (String::new(), last.clone())),
            _ => None,
        };
        let Some(key) = key else { return out; };
        let Some(sigs) = self.method_overloads.get(&key) else { return out; };
        let chosen: Option<&MethodSig> = self.resolved_callees.get(&e.id)
            .and_then(|chosen_span| sigs.iter().find(|s| s.fn_span == Some(*chosen_span)))
            .or_else(|| sigs.last());
        if let Some(sig) = chosen {
            for (i, m) in sig.param_modes.iter().enumerate() {
                if *m == 2 { out.insert(i); }
            }
        }
        out
    }

    /// Собрать подмножество `active`, встречающееся РОВНО ОДИН раз внутри
    /// `e`, В consume-параметр-позиции (любая глубина — Call-аргументы на
    /// любом уровне вложенности, прозрачные обёртки `Try`/`Bang`/`RefArg`/
    /// `As`/`Is`/`Unary`/`Binary`/`Index`/`TurboFish`/`Member`-receiver).
    /// Plan 201 non-consume-position fix (2026-07-13): чекер теперь
    /// санкционирует НЕ только единственное consume-позиционное вхождение
    /// (disarm), но и ЛЮБОЕ количество вхождений ЦЕЛИКОМ вне consume-
    /// позиции (receiver / view- / mut-аргумент — обычное использование,
    /// БЕЗ disarm'а, см. `types::mod::classify_guard_scan`). Codegen
    /// больше не может слепо доверять «любое найденное вхождение — вынос»
    /// (это ломало `s.share()`-паттерн — receiver, не consume-арг) —
    /// считаем occurrences ПОЗИЦИОННО (`call_consume_arg_idxs`) и
    /// возвращаем имя, ТОЛЬКО если оно встретилось единожды И это вхождение
    /// — consume-параметр.
    /// `[M-178-consume-field-ctor-from-var]` × D188 v3: consume-поля record-
    /// литерала (зеркало checker'ского `ConsumeRegistry::consume_fields_for_lit`).
    /// Типизированный литерал — прямой lookup по последнему сегменту пути;
    /// анонимный (`type_name: None`) — unique структурный field-set match.
    fn consume_fields_for_lit(
        &self,
        type_name: &Option<Vec<String>>,
        fields: &[crate::ast::RecordLitField],
    ) -> Option<&HashSet<String>> {
        if let Some(p) = type_name {
            return p.last().and_then(|tn| self.record_consume_fields.get(tn));
        }
        let lit_names: Vec<&str> = fields.iter()
            .filter(|f| !f.is_spread)
            .map(|f| f.name.as_str())
            .collect();
        if lit_names.is_empty() {
            return None;
        }
        let mut found: Option<&String> = None;
        for (tn, fnames) in &self.record_field_names {
            if lit_names.iter().all(|n| fnames.contains(*n)) {
                if found.is_some() {
                    return None; // ambiguous — консервативно ничего
                }
                found = Some(tn);
            }
        }
        found.and_then(|tn| self.record_consume_fields.get(tn))
    }

    pub(super) fn collect_reconsume_disarm_names(
        &self,
        e: &Expr,
        active: &std::collections::HashSet<String>,
    ) -> std::collections::HashSet<String> {
        let mut occs: std::collections::HashMap<String, Vec<bool>> = std::collections::HashMap::new();
        self.collect_reconsume_occurrences_rec(e, active, &mut occs);
        occs.into_iter()
            .filter(|(_, v)| v.len() == 1 && v[0])
            .map(|(k, _)| k)
            .collect()
    }

    fn collect_reconsume_occurrences_rec(
        &self,
        e: &Expr,
        active: &std::collections::HashSet<String>,
        occs: &mut std::collections::HashMap<String, Vec<bool>>,
    ) {
        match &e.kind {
            ExprKind::Ident(name) => {
                if active.contains(name) {
                    occs.entry(name.clone()).or_default().push(false);
                }
            }
            ExprKind::Call { func, args, .. } => {
                let func_u = func.unwrap_turbofish();
                let consume_idxs = self.call_consume_arg_idxs(e, &func_u.kind);
                if let ExprKind::Member { obj, .. } = &func_u.kind {
                    self.collect_reconsume_occurrences_rec(obj, active, occs);
                }
                for (i, a) in args.iter().enumerate() {
                    let ax = a.expr();
                    if let ExprKind::Ident(name) = &ax.kind {
                        if active.contains(name) {
                            occs.entry(name.clone()).or_default()
                                .push(consume_idxs.contains(&i));
                            continue;
                        }
                    }
                    self.collect_reconsume_occurrences_rec(ax, active, occs);
                }
            }
            ExprKind::Member { obj, .. } => {
                self.collect_reconsume_occurrences_rec(obj, active, occs);
            }
            ExprKind::Index { obj, index } => {
                self.collect_reconsume_occurrences_rec(obj, active, occs);
                self.collect_reconsume_occurrences_rec(index, active, occs);
            }
            ExprKind::TurboFish { base, .. } => {
                self.collect_reconsume_occurrences_rec(base, active, occs);
            }
            ExprKind::Try(i) | ExprKind::Bang(i) | ExprKind::RefArg(i)
            | ExprKind::Unary { operand: i, .. } => {
                self.collect_reconsume_occurrences_rec(i, active, occs);
            }
            ExprKind::As(i, _) | ExprKind::Is(i, _) => {
                self.collect_reconsume_occurrences_rec(i, active, occs);
            }
            ExprKind::Binary { left, right, .. } => {
                self.collect_reconsume_occurrences_rec(left, active, occs);
                self.collect_reconsume_occurrences_rec(right, active, occs);
            }
            ExprKind::Coalesce(a, b) => {
                self.collect_reconsume_occurrences_rec(a, active, occs);
                self.collect_reconsume_occurrences_rec(b, active, occs);
            }
            // `[M-178-consume-field-ctor-from-var]` × D188 v3 (2026-07-13):
            // consume-поле record-литерала = consume-позиция (зеркало
            // checker'ского `scan_guard_rec`). Инициализация consume-поля
            // guarded-биндингом в tail/return EXPR — санкционированный
            // вынос: дизарм при конструировании литерала.
            ExprKind::RecordLit { type_name, fields, inferred_map_v, .. } => {
                let consume_field_names: Option<&HashSet<String>> =
                    if inferred_map_v.is_some() {
                        None
                    } else {
                        self.consume_fields_for_lit(type_name, fields)
                    };
                for f in fields {
                    let is_consume_field = !f.is_spread && consume_field_names
                        .map_or(false, |s| s.contains(f.name.as_str()));
                    match &f.value {
                        Some(v) => {
                            if let ExprKind::Ident(name) = &v.kind {
                                if active.contains(name) {
                                    occs.entry(name.clone()).or_default()
                                        .push(is_consume_field);
                                    continue;
                                }
                            }
                            self.collect_reconsume_occurrences_rec(v, active, occs);
                        }
                        // D52 punning `{ name }` — implied ident `name`.
                        None if !f.is_spread => {
                            if active.contains(f.name.as_str()) {
                                occs.entry(f.name.clone()).or_default()
                                    .push(is_consume_field);
                            }
                        }
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// Emit EXPR (`return EXPR` value), дизармя `names` (подмножество
    /// `self.reconsume_scopes`) в момент передачи владения (см. блок-
    /// комментарий выше). `e` — Call на любом уровне: рекурсивно hoist'ит
    /// args, дизармит те `names`, что встретились ПРЯМЫМИ аргументами
    /// ЭТОГО вызова, сразу после того как все его args вычислены, затем
    /// делегирует итоговый (args-hoisted) Call в штатный `emit_expr`.
    /// Non-Call обёртки (`Try`/`As`/…) — прозрачная рекурсия. Прочие формы
    /// (Match/If как ПРЯМОЕ значение return) — консервативный fallback:
    /// disarm перед вычислением всего EXPR (за пределами узкого амендмента
    /// v3 — вложенность Call-в-Call, засвидетельствованная в nova-tls).
    /// Plan 217: resolve `name` to the C `_active` flag it should disarm, if
    /// any — checks `reconsume_scopes` first (re-consume `consume X { … }`
    /// blocks always use entry index 0, D188-амендмент Plan 201), then
    /// `auto_cleanup_active` (bare auto-cleanup consume-lets, arbitrary
    /// index within their block). Most-recently-armed wins (`.rev()`),
    /// mirroring shadowing semantics already used by `reconsume_scopes`
    /// alone before 217.
    /// План 253.4 Ф.1 (№480, решение владельца 2026-08-08): дизарм-резолв
    /// БЕЗ РЕЕСТРОВ. Прежде здесь искались два независимых стека
    /// (`reconsume_scopes`, `auto_cleanup_active`), наполнявшихся в двух
    /// РАЗНЫХ местах, каждое под свою форму объявления — и форма
    /// `spawn consume a, b { … }` не попадала ни в один (№456: двойное
    /// потребление, use-after-free, зависание в `GC_gcollect()`).
    ///
    /// Теперь спрашивается ровно та структура, которая ВЛАДЕЕТ флагом и его
    /// `defer`'ом — стек defer-скоупов. Запись (`DeferEntry` +
    /// `ConsumePolicy`) несёт имя переменной, имя флага и политику очистки
    /// ОДНИМ объектом, созданным одной операцией: завести флаг и «забыть
    /// зарегистрировать» его теперь невыразимо — регистрации нет.
    /// Теневание — обход стека с конца (внутренний скоуп раньше внешнего),
    /// в точности как у самих C-областей видимости.
    pub(super) fn disarm_var_for(&self, name: &str) -> Option<String> {
        for scope in self.defer_scopes.iter().rev() {
            for entry in scope.entries.iter().rev() {
                let Some(policy) = &entry.consume_policy else { continue };
                if policy.nova_binding.as_deref() == Some(name) {
                    return Some(entry.active_var.clone());
                }
            }
        }
        None
    }

    // D432 (#2382). A conditional return transfers only the selected owner.
    // Mark result expressions, never conditions, statements or call operands.
    // Their cleanup flags must change inside the selected branch, after its
    // preceding statements (which may throw) and before its defers run.
    pub(super) fn mark_return_branches(&mut self, value: &Expr) {
        match &value.kind {
            ExprKind::Block(b) => self.mark_return_block(b),
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                self.mark_return_block(then);
                match else_.as_ref() {
                    Some(ElseBranch::Block(b)) => self.mark_return_block(b),
                    Some(ElseBranch::If(e)) => self.mark_return_branches(e),
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.mark_return_leaf(e),
                        MatchArmBody::Block(b) => self.mark_return_block(b),
                    }
                }
            }
            _ => {}
        }
    }

    fn mark_return_block(&mut self, block: &Block) {
        if let Some(tail) = &block.trailing {
            self.mark_return_leaf(tail);
        }
    }

    fn mark_return_leaf(&mut self, e: &Expr) {
        if matches!(e.kind, ExprKind::Ident(_) | ExprKind::TupleLit(_)) {
            if e.id.is_set() { self.returned_leaves.insert(e.id); }
        } else {
            self.mark_return_branches(e);
        }
    }

    /// D133 (#1092), D432 (#2328): transfer the bindings in a returned
    /// tuple only after all its elements have been evaluated. A throw while
    /// building it must still clean up the owners. Calls and other uses of
    /// a binding inside an element are not themselves tuple transfers.
    ///
    /// A discarded tail has no recipient. Leave cleanup armed for every
    /// owner, including owners inside nested tuples.
    pub(super) fn disarm_returned_value(&mut self, value: &Expr, discarded: bool) {
        if discarded {
            return;
        }
        if let ExprKind::TupleLit(items) = &value.kind {
            for item in items {
                self.disarm_returned_value(item, false);
            }
        } else {
            self.disarm_binding_source(value);
        }
    }

    /// D133, D432 §4 (#1711): a bare source transfers its cleanup obligation
    /// to the new owner. Emit on the path that took the value, keeping the
    /// source entry available to other paths through the same scope.
    pub(super) fn disarm_binding_source(&mut self, init: &Expr) {
        if let ExprKind::Ident(source) = &init.kind {
            if let Some(flag) = self.disarm_var_for(source) {
                self.line(&format!("{flag} = 0;  /* D432: ownership transferred */"));
            }
        }
    }

    /// A condition, a call argument, a statement of a block -- none of them
    /// is the field's value. A literal built there was handed to ITS recipient
    /// (`sink(Inner{ res: x })`, form O) and is flushed where it was built.
    fn record_lit_value_leaves(value: &Expr, wrapped: bool, out: &mut Vec<crate::ast::ExprId>) {
        match &value.kind {
            ExprKind::RecordLit { .. } => {
                if value.id.is_set() { out.push(value.id); }
            }
            // A binding as the WHOLE field value is the unconditional case
            // (`record_lit_moved_sources`); under a wrapper it is one path.
            ExprKind::Ident(_) => {
                if wrapped && value.id.is_set() { out.push(value.id); }
            }
            ExprKind::Block(b) => {
                if let Some(t) = &b.trailing { Self::record_lit_value_leaves(t, true, out); }
            }
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                Self::record_lit_block_leaves(then, out);
                match else_.as_ref() {
                    Some(ElseBranch::Block(b)) => Self::record_lit_block_leaves(b, out),
                    Some(ElseBranch::If(e)) => Self::record_lit_value_leaves(e, true, out),
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(e) => Self::record_lit_value_leaves(e, true, out),
                        MatchArmBody::Block(b) => Self::record_lit_block_leaves(b, out),
                    }
                }
            }
            _ => {}
        }
    }

    fn record_lit_block_leaves(block: &Block, out: &mut Vec<crate::ast::ExprId>) {
        if let Some(t) = &block.trailing { Self::record_lit_value_leaves(t, true, out); }
    }

    /// The consume fields' values of a typed or an anonymous record literal
    /// (`record_lit_moved_sources`'s rule).
    fn record_lit_consume_values<'a>(&self, lit: &'a Expr) -> Vec<&'a Expr> {
        let ExprKind::RecordLit { type_name, fields, inferred_map_v: None, .. } = &lit.kind else {
            return Vec::new();
        };
        let Some(consume_fields) = self.consume_fields_for_lit(type_name, fields) else {
            return Vec::new();
        };
        fields.iter()
            .filter(|f| !f.is_spread && consume_fields.contains(&f.name))
            .filter_map(|f| f.value.as_ref())
            .collect()
    }

    /// The markers a value needs: one per value leaf, plus the leaves of
    /// every nested literal (`record_lit_value_leaves`'s walk).
    fn record_lit_marker_count(&self, value: &Expr, wrapped: bool) -> usize {
        match &value.kind {
            ExprKind::RecordLit { .. } => {
                1 + self.record_lit_consume_values(value).iter()
                    .map(|v| self.record_lit_marker_count(v, false))
                    .sum::<usize>()
            }
            ExprKind::Ident(_) => usize::from(wrapped),
            ExprKind::Block(b) => {
                b.trailing.as_ref().map_or(0, |t| self.record_lit_marker_count(t, true))
            }
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                let mut n = then.trailing.as_ref().map_or(0, |t| self.record_lit_marker_count(t, true));
                match else_.as_ref() {
                    Some(ElseBranch::Block(b)) => {
                        n += b.trailing.as_ref().map_or(0, |t| self.record_lit_marker_count(t, true));
                    }
                    Some(ElseBranch::If(e)) => n += self.record_lit_marker_count(e, true),
                    None => {}
                }
                n
            }
            ExprKind::Match { arms, .. } => arms.iter().map(|arm| match &arm.body {
                MatchArmBody::Expr(e) => self.record_lit_marker_count(e, true),
                MatchArmBody::Block(b) => {
                    b.trailing.as_ref().map_or(0, |t| self.record_lit_marker_count(t, true))
                }
            }).sum(),
            _ => 0,
        }
    }

    /// The `consume X = e` bindings declared INSIDE the blocks of a field's
    /// value: the blocks of a value, their `if` / `match` branches, the nested
    /// literals' fields. Each may be re-homed by `record_lit_rehome`. The
    /// syntactic gate of `block_has_auto_cleanup_lets`: only a bare
    /// `consume X = e` can own a cleanup flag.
    fn record_lit_local_decls<'a>(&self, value: &'a Expr, out: &mut Vec<&'a crate::ast::LetDecl>) {
        match &value.kind {
            ExprKind::Block(b) => self.record_lit_local_decls_block(b, out),
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                self.record_lit_local_decls_block(then, out);
                match else_.as_ref() {
                    Some(ElseBranch::Block(b)) => self.record_lit_local_decls_block(b, out),
                    Some(ElseBranch::If(e)) => self.record_lit_local_decls(e, out),
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.record_lit_local_decls(e, out),
                        MatchArmBody::Block(b) => self.record_lit_local_decls_block(b, out),
                    }
                }
            }
            ExprKind::RecordLit { .. } => {
                for v in self.record_lit_consume_values(value) {
                    self.record_lit_local_decls(v, out);
                }
            }
            _ => {}
        }
    }

    fn record_lit_local_decls_block<'a>(&self, block: &'a Block, out: &mut Vec<&'a crate::ast::LetDecl>) {
        for s in &block.stmts {
            match s {
                Stmt::Let(d) if d.consume && matches!(d.pattern, crate::ast::Pattern::Ident { .. }) => {
                    out.push(d);
                }
                Stmt::Expr(e) => self.record_lit_local_decls(e, out),
                _ => {}
            }
        }
        if let Some(t) = &block.trailing { self.record_lit_local_decls(t, out); }
    }

    /// 221.1 №2595: the record literal `lit` is about to be built. The frame
    /// remembers the leaves of its consume fields' values, so a literal built
    /// in one branch of a field's `if` knows it is part of this value.
    ///
    /// A ROOT literal declares, here before its field values: one marker per
    /// value leaf of its own and of every literal under it, and one holder per
    /// binding declared inside the fields' blocks. Every one of them is read
    /// where the root completes -- in this C scope, never inside a branch. A
    /// root with a holder opens its own guard (`RecordLitGuard`) right here.
    pub(super) fn record_lit_begun(&mut self, lit: &Expr) {
        let root = self.record_lit_transfers.last()
            .filter(|p| p.leaves.contains_key(&lit.id))
            .map_or(self.record_lit_transfers.len(), |p| p.root);
        let mut frame = RecordLitTransfer {
            leaves: Default::default(),
            depth: self.defer_scopes.len(),
            root,
            markers: Vec::new(),
            marker_next: 0,
            ptr_hoists: Vec::new(),
            val_hoists: Vec::new(),
            taken: Vec::new(),
            moved: Vec::new(),
            paths: Vec::new(),
            guard: None,
        };
        let mut marker_count = 0;
        let mut locals = Vec::new();
        let mut leaves = Vec::new();
        for v in self.record_lit_consume_values(lit) {
            Self::record_lit_value_leaves(v, false, &mut leaves);
            marker_count += self.record_lit_marker_count(v, false);
            self.record_lit_local_decls(v, &mut locals);
        }
        frame.leaves.extend(leaves.into_iter().map(|id| (id, None)));
        if root == self.record_lit_transfers.len() {
            // Every C name is minted up front, while no frame is borrowed.
            frame.markers = (0..marker_count).map(|_| self.fresh_tmp_named("moved")).collect();
            for marker in &frame.markers {
                self.line(&format!("int {marker} = 0;  /* №2595: the path that built a field's value */"));
            }
            for decl in &locals {
                // A value-record binding (`NovaValue_T`, passed as `(&x)`) can
                // only wait in a holder of its own type; its type is read here
                // for that declaration alone. A pointer binding needs no type.
                let value_ty = self.auto_cleanup_qualifies(decl)
                    .filter(|ty| ty.starts_with("NovaValue_") && !ty.ends_with('*'));
                let holder = self.fresh_tmp_named("rlh");
                // volatile: written after the guard's setjmp, read on its landing.
                match &value_ty {
                    Some(ty) => {
                        self.line(&format!("volatile {ty} {holder};  /* №2595: the resource waits with the literal */"));
                        self.line(&format!("(void)sizeof({holder});"));
                        frame.val_hoists.push((holder.clone(), ty.clone(), self.auto_cleanup_type_name(ty)));
                    }
                    None => {
                        self.line(&format!("void* volatile {holder} = NULL;  /* №2595: the resource waits with the literal */"));
                        self.line(&format!("(void)({holder});"));
                        frame.ptr_hoists.push(holder.clone());
                    }
                }
                self.line(&format!("volatile int {holder}_active = 0;"));
                self.line(&format!("volatile int64_t {holder}_prevdl = 0;"));
                self.line(&format!("volatile int {holder}_ccount = 0;"));
                self.line(&format!("(void)({holder}_prevdl);"));
            }
            frame.taken = vec![false; frame.ptr_hoists.len() + frame.val_hoists.len()];
            if !frame.taken.is_empty() {
                frame.guard = Some(self.record_lit_guard_open());
            }
        }
        self.record_lit_transfers.push(frame);
    }

    /// №2595: open the guard of a root record literal, after its holders are
    /// declared and before its first field value. Mirrors the two frames of
    /// `enter_defer_scope`; unlike a block's, the landing code is written by
    /// `record_lit_guard_close` at the END of the literal and reached by
    /// `goto`, so it can name every holder armed meanwhile.
    fn record_lit_guard_open(&mut self) -> RecordLitGuard {
        self.defer_block_counter += 1;
        let block_id = self.defer_block_counter;
        let ff = format!("_defer_{block_id}_ff");
        let itf = format!("_defer_{block_id}_if");
        self.line(&format!("volatile int _defer_{block_id}_ff_popped = 0;"));
        self.line(&format!("volatile int _defer_{block_id}_if_popped = 0;"));
        self.line(&format!("NovaFailFrame {ff};"));
        self.line(&format!("NovaInterruptFrame {itf};"));
        self.line(&format!("nova_fail_push(&{ff});"));
        self.line(&format!("nova_interrupt_push_defer(&{itf});"));
        self.line(&format!("if (setjmp({ff}.jmp) != 0) {{ goto _nv_rl_{block_id}_land; }}"));
        self.line(&format!("if (setjmp({itf}.jmp) != 0) {{ goto _nv_rl_{block_id}_iland; }}"));
        // A scope of the common stack: an early exit (`return`, `break`)
        // between the two setjmps cleans the holders and pops both frames
        // through `emit_early_exit_cleanup`, like any block's.
        self.defer_scopes.push(DeferScope {
            lookup_only: false,
            supervised_leave: None,
            with_leave: None,
            forbid_prev: None,
            block_id,
            entries: Vec::new(),
            next_idx: 0,
            needs_failframe: true,
            failframe_var: ff,
            failframe_popped_var: format!("_defer_{block_id}_ff_popped"),
            intframe_var: itf,
            intframe_popped_var: format!("_defer_{block_id}_if_popped"),
            is_loop_body: false,
        });
        RecordLitGuard { block_id, scope: self.defer_scopes.len() - 1 }
    }

    /// №2595: close the guard of a root literal: the literal is complete, the
    /// frames come down; then its two landings, reached only by a longjmp.
    /// FAIL: every armed holder is cleaned with the outcome of the frame
    /// (LIFO, a failing cleanup composes into the suppressed chain), the
    /// frames are popped and the error travels on, transparent, to the scope
    /// around the literal. INTERRUPT: the same with `Interrupt`, then the
    /// interrupt is re-issued with its value. Neither falls through.
    fn record_lit_guard_close(&mut self, guard: &RecordLitGuard) -> Result<(), String> {
        let RecordLitGuard { block_id, scope } = *guard;
        let ff = format!("_defer_{block_id}_ff");
        let itf = format!("_defer_{block_id}_if");
        let entries = match self.defer_scopes.get(scope) {
            Some(s) if s.block_id == block_id => s.entries.clone(),
            _ => return Err("#2595: the guard of a record literal is not on the defer-scope stack".into()),
        };
        self.line("nova_fail_pop();");
        self.line(&format!("_defer_{block_id}_ff_popped = 1;"));
        self.line("nova_interrupt_pop();");
        self.line(&format!("_defer_{block_id}_if_popped = 1;"));
        self.line(&format!("goto _nv_rl_{block_id}_done;"));
        self.line(&format!("_nv_rl_{block_id}_land: ;"));
        self.indent += 1;
        self.emit_landing_refresh();
        self.line(&format!("nova_interrupt_leave(&{itf});"));
        let chain = format!("_defer_{block_id}_throw_chain");
        self.line(&format!("NovaErrorChain* {chain} = {ff}.error_suppressed;"));
        for (i, entry) in entries.iter().enumerate().rev() {
            if let Some(policy) = &entry.consume_policy {
                self.line(&format!("if ({}) {{", entry.active_var));
                self.indent += 1;
                self.line(&format!("{} = 0;", entry.active_var));
                let df = format!("_defer_{block_id}_{i}_cdf");
                self.emit_consume_entry_cleanup(
                    policy,
                    DeferOutcome::FromFrame(&ff),
                    &df,
                    ConsumeTail::FailChain { failframe: ff.clone(), chain: chain.clone() });
                self.indent -= 1;
                self.line("}");
            }
        }
        self.line("nova_fail_pop();");
        self.line(&format!("_defer_{block_id}_ff_popped = 1;"));
        self.line(&format!("_defer_{block_id}_if_popped = 1;"));
        self.line(&format!("{ff}.error_suppressed = {chain};"));
        self.line(&format!("nova_scope_exit(&{ff}, NOVA_SCOPE_EXIT_TRANSPARENT);"));
        self.indent -= 1;
        self.line(&format!("_nv_rl_{block_id}_iland: ;"));
        self.indent += 1;
        self.emit_landing_refresh();
        self.line(&format!("_nova_fail_top = {ff}.prev;"));
        self.line(&format!("_defer_{block_id}_ff_popped = 1;"));
        for (i, entry) in entries.iter().enumerate().rev() {
            if let Some(policy) = &entry.consume_policy {
                self.line(&format!("if ({}) {{", entry.active_var));
                self.indent += 1;
                self.line(&format!("{} = 0;", entry.active_var));
                let df = format!("_defer_{block_id}_{i}_icdf");
                self.emit_consume_entry_cleanup(policy, DeferOutcome::Interrupt, &df, ConsumeTail::Swallow);
                self.indent -= 1;
                self.line("}");
            }
        }
        self.line("nova_interrupt_pop();");
        self.line(&format!("_defer_{block_id}_if_popped = 1;"));
        self.line(&format!(
            "if ({itf}.value_ptr) {{ nova_interrupt_ptr({itf}.value_ptr); }} else {{ nova_interrupt({itf}.value); }}"));
        self.indent -= 1;
        self.line(&format!("_nv_rl_{block_id}_done: ;"));
        match self.defer_scopes.last() {
            Some(s) if s.block_id == block_id => { self.defer_scopes.pop(); Ok(()) }
            _ => Err("#2595: a defer scope opened inside a record literal is still open at its end".into()),
        }
    }

    /// Like `disarm_var_for`, and names the defer scope the entry lives in.
    fn disarm_flag_scope_for(&self, name: &str) -> Option<(String, usize)> {
        for (depth, scope) in self.defer_scopes.iter().enumerate().rev() {
            for entry in scope.entries.iter().rev() {
                let Some(policy) = &entry.consume_policy else { continue; };
                if policy.nova_binding.as_deref() == Some(name) {
                    return Some((entry.active_var.clone(), depth));
                }
            }
        }
        None
    }

    /// The marker of leaf `id` in the frame of the literal being built,
    /// out of the root's declarations. `None` when `id` is not a value leaf
    /// of the innermost literal.
    fn record_lit_marker_for(&mut self, id: crate::ast::ExprId) -> Option<String> {
        if !id.is_set() { return None; }
        let root = self.record_lit_transfers.last()?.root;
        if let Some(Some(marker)) = self.record_lit_transfers.last().and_then(|f| f.leaves.get(&id)) {
            return Some(marker.clone());
        }
        let marker = {
            let root_frame = self.record_lit_transfers.get_mut(root)?;
            let marker = root_frame.markers.get(root_frame.marker_next)?.clone();
            root_frame.marker_next += 1;
            marker
        };
        *self.record_lit_transfers.last_mut()?.leaves.get_mut(&id)? = Some(marker.clone());
        Some(marker)
    }

    /// A binding declared INSIDE a field's block was moved into a literal
    /// that is still part of a root literal. Its own flag dies with its C
    /// block -- before the root is known to succeed. The resource moves up
    /// instead: into a holder declared with the root, guarded by an entry of
    /// the root's own guard scope (`RecordLitGuard`), whose landings clean up
    /// when the root fails. Armed first; the local flag is discharged only
    /// once the holder guards the resource.
    ///
    /// Returns the holder's flag: `(C flag, defer-scope index)`. `Err` when
    /// the root has no holder for the binding: its resource would be lost on
    /// a later failure, so the literal is refused instead of leaking it.
    fn record_lit_rehome(&mut self, found: &(String, usize)) -> Result<(String, usize), String> {
        let root = match self.record_lit_transfers.last() {
            Some(f) => f.root,
            None => return Err("#2595: a binding to move with no record literal being emitted".into()),
        };
        let policy = self.defer_scopes[found.1].entries.iter()
            .find(|e| e.active_var == found.0)
            .and_then(|e| e.consume_policy.clone())
            .ok_or_else(|| "#2595: the cleanup flag of a moved binding has no defer entry".to_string())?;
        let by_value = policy.c_binding.starts_with('(');
        // (holder, the guard's scope, the C type of a value-record holder)
        let (holder, scope, value_ty) = {
            let root_frame = self.record_lit_transfers.get_mut(root)
                .ok_or_else(|| "#2595: the root record literal's frame is gone".to_string())?;
            let scope = root_frame.guard.as_ref()
                .ok_or_else(|| format!(
                    "#2595: a binding declared inside a record literal's field (`{}`) has no holder in the literal",
                    policy.type_name))?
                .scope;
            let ptr_n = root_frame.ptr_hoists.len();
            let slot = if by_value {
                (ptr_n..root_frame.taken.len()).find(|&k| {
                    !root_frame.taken[k] && root_frame.val_hoists[k - ptr_n].2 == policy.type_name
                })
            } else {
                (0..ptr_n).find(|&k| !root_frame.taken[k])
            }
            .ok_or_else(|| format!(
                "#2595: no free holder of its type for a binding declared inside a record literal's field (`{}`)",
                policy.type_name))?;
            root_frame.taken[slot] = true;
            if by_value {
                let (holder, ty, _) = root_frame.val_hoists[slot - ptr_n].clone();
                (holder, scope, Some(ty))
            } else {
                (root_frame.ptr_hoists[slot].clone(), scope, None)
            }
        };
        let active = format!("{holder}_active");
        let c_binding = match &value_ty {
            // The volatile holder keeps the value across a jump. Cleanup takes a fresh copy.
            Some(_) => {
                self.line(&format!("{holder} = *{};  /* №2595: the resource waits with the literal */", policy.c_binding));
                holder.clone()
            }
            None => {
                self.line(&format!("{holder} = {};  /* №2595: the resource waits with the literal */", policy.c_binding));
                format!("(void*){holder}")
            }
        };
        self.line(&format!("{active} = 1;"));
        self.disarm_lit_flags(std::slice::from_ref(found), None);
        self.defer_scopes[scope].entries.push(DeferEntry {
            active_var: active.clone(),
            body: Expr::new(ExprKind::UnitLit, Span::default()),
            outcome_binding: None,
            consume_policy: Some(ConsumePolicy {
                type_name: policy.type_name,
                c_binding,
                volatile_value_type: value_ty,
                prev_deadline_var: format!("{holder}_prevdl"),
                has_resource_trace: policy.has_resource_trace,
                count_var: format!("{holder}_ccount"),
                threshold_var: policy.threshold_var,
                // Nobody's binding any more: no name resolves to it.
                nova_binding: None,
                re_consume: false,
            }),
        });
        Ok((active, scope))
    }

    /// `found` must outlive the root literal. One declared before the root
    /// began already does; one declared inside the fields is re-homed.
    fn record_lit_keep_or_rehome(&mut self, found: (String, usize)) -> Result<Option<(String, usize)>, String> {
        // The ROOT's depth, not the inner literal's: a binding of a block
        // around an inner literal closes before the root completes all the same.
        // A holder lives in the root's own guard scope, AT that depth: it was
        // re-homed already and goes up as it is.
        let root_depth = match self.record_lit_transfers.last() {
            Some(f) => self.record_lit_transfers[f.root].depth,
            None => usize::MAX,
        };
        if found.1 <= root_depth {
            return Ok(Some(found));
        }
        self.record_lit_rehome(&found).map(Some)
    }

    /// 221.1 №2595: a value leaf of the innermost literal's consume field was
    /// built on this path and moves `names` (resolved here, in their own
    /// scope -- a same-named binding of the enclosing scope is never taken).
    /// They are written under the leaf's marker, when the root completes.
    pub(super) fn record_lit_leaf_moved(&mut self, leaf: crate::ast::ExprId, names: Vec<String>) -> Result<(), String> {
        if self.record_lit_transfers.is_empty() { return Ok(()); }
        // The marker first: a re-homed holder is discharged, on success, under
        // it -- so nothing moves before it is known to exist.
        let Some(marker) = self.record_lit_marker_for(leaf) else { return Ok(()); };
        let mut kept = Vec::new();
        for name in names {
            let Some(found) = self.disarm_flag_scope_for(&name) else { continue; };
            if let Some(found) = self.record_lit_keep_or_rehome(found)? {
                kept.push(found);
            }
        }
        if kept.is_empty() { return Ok(()); }
        self.line(&format!("{marker} = 1;  /* №2595: this path built the field's value */"));
        if let Some(frame) = self.record_lit_transfers.last_mut() {
            frame.paths.push((marker, kept));
        }
        Ok(())
    }

    fn disarm_lit_flags(&mut self, flags: &[(String, usize)], cond: Option<&str>) {
        let one = |this: &mut Self, flag: &str| {
            this.line(&format!("{flag} = 0;  /* №2595: consume moved into a record literal field */"));
        };
        match cond {
            None => for (flag, _) in flags { one(self, flag); },
            Some(cond) => {
                self.line(&format!("if ({cond}) {{"));
                self.indent += 1;
                for (flag, _) in flags { one(self, flag); }
                self.indent -= 1;
                self.line("}");
            }
        }
    }

    /// 221.1 №2595: the record literal `lit` was built (`built`), or its
    /// construction failed and nothing of it exists. A consume field
    /// initialised from a binding moves that binding (D133, M-178): the emitter
    /// used to leave the binding's auto-cleanup armed, so the producer cleaned
    /// the resource at its exit after handing it out inside the record.
    ///
    /// The flags change when a value actually leaves, on the path that built it:
    /// * a literal or a binding that is a consume field's value -- directly or
    ///   through `if` / `match` / a block -- belongs to the enclosing literal:
    ///   its flags go up and change hands when the outer value is complete. A
    ///   failure in a later field (or an invariant) leaves every earlier
    ///   resource armed, on every path;
    /// * a literal built anywhere else -- inside a call's argument
    ///   (`sink(Inner{ res: x })`), inside a condition -- was handed to ITS
    ///   recipient when it was built. It is flushed here, where it was built.
    ///
    /// The resolver is the defer-scope stack itself (`disarm_var_for`): the
    /// binding, its block and its function. A must-consume literal is never
    /// discarded: the checker refuses it (`E_CONSUME_TEMPORARY_DISCARDED`).
    pub(super) fn record_lit_ended(&mut self, lit: &Expr, built: bool) -> Result<(), String> {
        let Some(mut frame) = self.record_lit_transfers.pop() else {
            return Ok(());
        };
        if built {
            for name in self.record_lit_moved_sources(lit) {
                if let Some(found) = self.disarm_flag_scope_for(&name) {
                    frame.moved.push(found);
                }
            }
            let part_of_outer = lit.id.is_set()
                && self.record_lit_transfers.last().is_some_and(|o| o.leaves.contains_key(&lit.id));
            if !part_of_outer {
                // Not a value of the literal below: it leaves from here.
                self.disarm_lit_flags(&frame.moved, None);
                for (cond, flags) in frame.paths {
                    self.disarm_lit_flags(&flags, Some(&cond));
                }
            } else {
                // Part of the outer literal's field: everything it moves waits for
                // the root, a binding declared inside the fields included.
                self.record_lit_hand_up(lit, frame.moved, frame.paths)?;
            }
        }
        // Last, after every flag of the root is where it belongs: the guard
        // of a root literal stands down.
        match &frame.guard {
            Some(guard) => self.record_lit_guard_close(guard),
            None => Ok(()),
        }
    }

    /// №2595: `record_lit_ended`, the part of an outer literal's field.
    fn record_lit_hand_up(
        &mut self,
        lit: &Expr,
        mut moved: Vec<(String, usize)>,
        paths: Vec<(String, Vec<(String, usize)>)>,
    ) -> Result<(), String> {
        let Some(marker) = self.record_lit_marker_for(lit.id) else { return Ok(()); };
        let mut kept_moved = Vec::new();
        for found in moved.drain(..) {
            if let Some(found) = self.record_lit_keep_or_rehome(found)? {
                kept_moved.push(found);
            }
        }
        let mut kept_paths = Vec::new();
        for (cond, flags) in paths {
            let mut kept = Vec::new();
            for found in flags {
                if let Some(found) = self.record_lit_keep_or_rehome(found)? {
                    kept.push(found);
                }
            }
            if !kept.is_empty() { kept_paths.push((cond, kept)); }
        }
        if kept_moved.is_empty() && kept_paths.is_empty() { return Ok(()); }
        self.line(&format!("{marker} = 1;  /* №2595: this path built the field's value */"));
        if let Some(outer) = self.record_lit_transfers.last_mut() {
            outer.paths.push((marker.clone(), kept_moved));
            for (cond, kept) in kept_paths {
                outer.paths.push((format!("{marker} && {cond}"), kept));
            }
        }
        Ok(())
    }

    /// 221.1 №2595: `e` is a binding that is the value of a consume field on
    /// one path (`pair: if c { p } else { q }`): its transfer is that path's.
    pub(super) fn record_lit_binding_leaf(&mut self, e: &Expr) -> bool {
        self.record_lit_transfers.last()
            .is_some_and(|f| matches!(e.kind, ExprKind::Ident(_)) && f.leaves.contains_key(&e.id))
    }

    /// The bindings THIS record literal moves by itself: the ones named by its
    /// consume fields, in a typed or an anonymous literal. A field that only
    /// reads a binding (a call, an expression) is a borrow and is not listed.
    /// The checker refuses a copy out of a record that holds consume fields
    /// (D133), so a spread has no source to follow.
    fn record_lit_moved_sources(&self, lit: &Expr) -> Vec<String> {
        let mut out = Vec::new();
        let ExprKind::RecordLit { type_name, fields, inferred_map_v, .. } = &lit.kind else {
            return out;
        };
        if inferred_map_v.is_some() {
            return out;
        }
        let Some(consume_fields) = self.consume_fields_for_lit(type_name, fields) else {
            return out;
        };
        for f in fields {
            if f.is_spread || !consume_fields.contains(&f.name) {
                continue;
            }
            match &f.value {
                Some(v) => {
                    if let ExprKind::Ident(name) = &v.kind {
                        out.push(name.clone());
                    }
                }
                // D52 punning `{ name }` -- the implied ident `name`.
                None => out.push(f.name.clone()),
            }
        }
        out
    }

    /// План 253.4 Ф.1: множество имён активных Plan-201 re-consume-guard'ов
    /// (`consume X { … }`) — вторая роль снятого реестра `reconsume_scopes`.
    /// Читается из того же стека defer-скоупов.
    pub(super) fn reconsume_active_names(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        for scope in &self.defer_scopes {
            for entry in &scope.entries {
                if let Some(policy) = &entry.consume_policy {
                    if policy.re_consume {
                        if let Some(n) = &policy.nova_binding {
                            out.insert(n.clone());
                        }
                    }
                }
            }
        }
        out
    }

    /// План 253.4 Ф.1: владение биндингом ушло из этого кадра насовсем
    /// (`spawn`/`detach consume` передаёт его файберу) — запись остаётся
    /// ради своего run-site'а, но по имени больше не находится. Замена
    /// прежнему `auto_cleanup_active.retain(…)`.
    pub(super) fn drop_disarm_binding(&mut self, name: &str) {
        for scope in self.defer_scopes.iter_mut().rev() {
            for entry in scope.entries.iter_mut().rev() {
                if let Some(policy) = &mut entry.consume_policy {
                    if policy.nova_binding.as_deref() == Some(name) {
                        policy.nova_binding = None;
                        return;
                    }
                }
            }
        }
    }

    /// Plan 217: if `e` is a Call, disarm auto-cleanup/re-consume bindings
    /// that are genuinely consumed by IT — either as the receiver of a
    /// registered consume-method (`X.method(...)`, gated on
    /// `consume_receiver_methods` — mirrors checker's `is_consume_method`),
    /// or as a direct argument at a `consume`-mode parameter position
    /// (`helper(X, other)`, gated on the RESOLVED callee's modes, #1100
    /// `resolved_consume_positions` — mirrors checker's `consume_args`/
    /// `consume_idxs`; found necessary via the `guard_cross_scope_transfer.
    /// nv` regression — MutexGuard `g` passed to a `consume`-param helper
    /// left `_active` armed after a legitimate transfer, double-`unlock`ing
    /// at the caller's scope-exit). Emits the disarm assignment right
    /// before `e` is evaluated. Called from every "statement-like"
    /// expression-emission site where `e`'s value is discarded (`Stmt::
    /// Expr`, block trailing) AND from the central `emit_expr` choke-point
    /// (covers nested/return/tail positions too) — a pure flag-write has no
    /// bearing on the computed value, so firing it unconditionally,
    /// wherever this exact Call node is emitted, is sound (idempotent on
    /// repeat). Gating on the registered-method/position sets (not "any
    /// method call"/"any direct arg") matters both ways: a `ro`/`mut`
    /// helper method or a `ro`/`mut`-param argument position must NOT
    /// disarm — the checker doesn't mark `X` consumed for those either, so
    /// disarming here would be a silent resource leak (the OPPOSITE
    /// failure mode from the double-cleanup this fixes).
    pub(super) fn disarm_auto_cleanup_receiver_call(&mut self, e: &Expr) {
        self.disarm_auto_cleanup_variant_ctor_args(e); // #666 third arm (child module)
        let ExprKind::Call { func, args, .. } = &e.kind else { return };
        // (a) receiver form `X.method(...)`.
        if let ExprKind::Member { obj, name: method_name } = &func.kind {
            if let ExprKind::Ident(recv_name) = &obj.kind {
                let recv_ty = self.var_types.get(recv_name).cloned().unwrap_or_default();
                let recv_ty_name = {
                    let t = self.debt_strip_nova_trim_start(&recv_ty);
                    t.strip_prefix("NovaValue_").map(|s| s.to_string()).unwrap_or(t)
                };
                let is_consuming_call = self.consume_receiver_methods
                    .get(&recv_ty_name)
                    .map_or(false, |ms| ms.contains(method_name));
                if is_consuming_call && self.resolved_consumes_receiver(e) {
                    if let Some(var) = self.disarm_var_for(recv_name) {
                        self.line(&format!(
                            "{} = 0;  /* Plan 217: consuming-вызов (receiver) — cleanup дизармлен */",
                            var));
                    }
                }
            }
        }
        // (b) direct call-argument at a `consume`-mode parameter position —
        // free-fn or method (args here EXCLUDE the receiver); #1100: positions
        // of the callee THIS call resolves to, not a union by name.
        let consume_positions: Option<HashSet<usize>> = self.resolved_consume_positions(e);
        if let Some(positions) = consume_positions {
            for (i, a) in args.iter().enumerate() {
                if !positions.contains(&i) { continue; }
                if let ExprKind::Ident(arg_name) = &a.expr().kind {
                    if let Some(var) = self.disarm_var_for(arg_name) {
                        self.line(&format!(
                            "{} = 0;  /* Plan 217: consume-param call-arg — cleanup дизармлен */",
                            var));
                    }
                }
            }
        }
    }
}
