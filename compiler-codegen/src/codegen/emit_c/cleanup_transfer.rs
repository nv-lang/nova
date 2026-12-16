//! D188 and D432 ownership transfer at calls, bindings and return leaves.
use super::*;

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
