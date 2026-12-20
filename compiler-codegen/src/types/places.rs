//! D133 "empty container" (registry 221.1 №2578). A record with consume
//! leaves is one place per leaf: `root.leaf` (`@inner.body`, `p.body`) is its
//! own path-sensitive slot in `states`, and the state of the record is
//! DERIVED from its leaves -- Live while no leaf is gone, closed (Consumed)
//! once every leaf is, otherwise partly consumed. Nothing is written into
//! the record's own slot for a leaf transfer, so a leaf read never looks
//! like a whole-record use, and a whole-record use after a leaf transfer is
//! refused by the same D131 text as any other use of a consumed binding.
use super::*;

/// Field separator inside a place key. Never occurs in a source name.
pub(super) const SEP: char = '.';

/// `a.b.c` rooted at a local or at `@` -> (root, field path).
pub(super) fn place_parts(e: &Expr) -> Option<(String, Vec<String>)> {
    let mut path = Vec::new();
    let mut cur = e;
    loop {
        match &cur.kind {
            ExprKind::Member { obj, name } => {
                path.push(name.clone());
                cur = obj;
            }
            ExprKind::Ident(name) => {
                path.reverse();
                return Some((name.clone(), path));
            }
            ExprKind::SelfAccess => {
                path.reverse();
                return Some(("@".into(), path));
            }
            _ => return None,
        }
    }
}

impl<'a> ConsumeCtx<'a> {
    /// Consume leaves of a module-local record: `None` for any other type
    /// (opaque, imported, sum, unknown) -- such a place closes only by its
    /// own transfer. Empty = an opaque-resource record declared `consume`.
    fn type_leaves(&self, ty: &str) -> Option<Vec<String>> {
        let td = self.module.items.first_type_decl(ty)?;
        let TypeDeclKind::Record(fields) = &td.kind else {
            return None;
        };
        Some(
            fields
                .iter()
                .filter(|f| {
                    f.consume
                        || matches!(
                            self.lin_reg.type_consume_level(&f.ty, self.module),
                            Some(ConsumeLevel::MustConsume)
                        )
                })
                .map(|f| f.name.clone())
                .collect(),
        )
    }

    pub(super) fn field_type(&self, ty: &str, field: &str) -> Option<String> {
        (self.field_types)(ty)?.get(field).cloned()
    }

    /// Type of the root's sub-place, when every step resolves.
    pub(super) fn place_type(&self, root: &str, path: &[String]) -> Option<String> {
        // The receiver is typed by the method; `@` itself has no slot type.
        let mut ty = if root == "@" {
            self.self_type.clone()?
        } else {
            self.root_type(root)?
        };
        for field in path {
            ty = self.field_type(&ty, field)?;
        }
        Some(ty)
    }

    /// Type of a whole root: the receiver's field for `@f`, the binding's
    /// type for a local. `None` for `@`.
    fn root_type(&self, root: &str) -> Option<String> {
        if let Some(field) = root.strip_prefix('@') {
            self.field_type(self.self_type.as_deref()?, field)
        } else {
            let canon = self.canonical(root);
            self.var_types
                .get(&canon)
                .or_else(|| self.var_types.get(root))
                .cloned()
        }
    }

    /// `@inner.body` for the receiver (`@inner` is the top-level slot),
    /// `p.body` for a local.
    fn place_key(root: &str, path: &[String]) -> String {
        let path = path
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(&SEP.to_string());
        if root == "@" {
            format!("@{path}")
        } else {
            format!("{root}{SEP}{path}")
        }
    }

    pub(super) fn is_must_consume(&self, ty: &str) -> bool {
        self.lin_reg.is_must_consume_name(ty)
    }

    /// Strict ancestors of a place key, outermost first: `@inner.body` ->
    /// [`@inner`], `p.inner.b` -> [`p`, `p.inner`].
    fn ancestors(key: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(i) = key[at..].find(SEP).map(|i| at + i) {
            at = i + 1;
            out.push(key[..i].to_string());
        }
        out
    }

    /// `true` when some state key lies strictly below `key`.
    fn has_descendants(&self, key: &str) -> bool {
        let prefix = format!("{key}{SEP}");
        self.states.keys().any(|k| k.starts_with(&prefix))
    }

    /// State of a place. A transferred ancestor closes it. Otherwise its own
    /// slot, else its consume leaves decide: Live while they are all Live,
    /// closed once every one is Consumed, otherwise partly consumed. A leaf
    /// with neither a slot nor a descendant slot is untouched (Live) and is
    /// not entered, so the walk follows real paths in `states` and a
    /// recursive type cannot loop.
    pub(super) fn place_state(&self, ty: Option<&str>, key: &str) -> VarState {
        for ancestor in Self::ancestors(key) {
            if let Some(state @ (VarState::Consumed(_) | VarState::MaybeConsumed(_))) =
                self.states.get(&ancestor)
            {
                return state.clone();
            }
        }
        if let Some(state @ (VarState::Consumed(_) | VarState::MaybeConsumed(_))) =
            self.states.get(key)
        {
            return state.clone();
        }
        // Untouched values have no field state. Avoid walking their record
        // declarations on every read, especially in large module groups.
        if !self.has_descendants(key) {
            return VarState::Live;
        }
        let Some(leaves) = ty.and_then(|ty| self.type_leaves(ty)) else {
            return VarState::Live;
        };
        leaves
            .iter()
            .map(|leaf| {
                let leaf_key = format!("{key}{SEP}{leaf}");
                if !self.states.contains_key(&leaf_key) && !self.has_descendants(&leaf_key) {
                    return VarState::Live;
                }
                let leaf_ty = ty.and_then(|ty| self.field_type(ty, leaf));
                self.place_state(leaf_ty.as_deref(), &leaf_key)
            })
            .reduce(|acc, state| consume_join2(&acc, &state))
            .unwrap_or(VarState::Live)
    }

    /// State of a place: the leaves are consulted only when its type resolved.
    fn slot_state(&self, key: &str, ty: Option<&str>) -> VarState {
        if ty.is_none() {
            self.states.get(key).cloned().unwrap_or(VarState::Live)
        } else {
            self.place_state(ty, key)
        }
    }

    /// Type behind a whole root name, for `use_var`: a receiver field or a
    /// local. `None` for `@` and for sub-place keys.
    pub(super) fn root_slot_type(&self, name: &str) -> Option<String> {
        if name == "@" || name.contains(SEP) {
            return None;
        }
        self.root_type(name)
    }

    /// Whole-use check of `root.path` (a consume leaf passed to a consume
    /// parameter, `consume x = p.leaf`, a consuming method on the leaf).
    pub(super) fn use_sub_place(
        &self,
        root: &str,
        path: &[String],
        span: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let key = Self::place_key(root, path);
        let ty = self.place_type(root, path);
        self.use_slot(&key, &key, ty.as_deref(), span, errors);
    }

    /// `root.path.method()` on a consume leaf: (root, path, leaf type) when
    /// the call takes the consuming form. The use check is the ordinary walk
    /// of the receiver expression; the caller closes the leaf after the
    /// arguments are walked.
    pub(super) fn leaf_call(
        &self,
        obj: &Expr,
        method: &str,
    ) -> Option<(String, Vec<String>, String)> {
        let (root, path) = place_parts(obj)?;
        // [INV-PROPERTY] A leaf requires a final field. Splitting off that
        // field excludes whole locals, and a receiver leaf also needs a parent.
        let (_, parents) = path.split_last()?;
        if root == "@" && parents.is_empty() {
            return None;
        }
        let ty = self.place_type(&root, &path)?;
        if !self.is_must_consume(&ty) || !self.recv_takes_consuming_form(&ty, method, "") {
            return None;
        }
        let root = if root == "@" {
            root
        } else {
            self.canonical(&root)
        };
        Some((root, path, ty))
    }

    /// D133. Assigning a field reads its parents but never reads the old
    /// value of the target. Only the owner of a fully closed place can
    /// install another resource. A plain sibling has no such obligation.
    pub(super) fn assign_receiver_place(
        &mut self,
        target: &Expr,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let Some((root, path)) = place_parts(target) else {
            return false;
        };
        if root != "@" || path.is_empty() {
            return false;
        }
        self.use_var("@", target.span, errors);
        let key = Self::place_key("@", &path);
        for ancestor in Self::ancestors(&key) {
            if matches!(
                self.states.get(&ancestor),
                Some(VarState::Consumed(_) | VarState::MaybeConsumed(_))
            ) {
                self.use_slot(&ancestor, &ancestor, None, target.span, errors);
                return true;
            }
        }
        let Some((field, parents)) = path.split_last() else {
            return false;
        };
        let tracked = if parents.is_empty() {
            self.receiver_fields.contains(field)
        } else {
            self.place_type("@", parents)
                .and_then(|ty| self.type_leaves(&ty))
                .is_some_and(|leaves| leaves.contains(field))
        };
        if tracked {
            let ty = self.place_type("@", &path);
            if !self.closed_on_all_paths(ty.as_deref(), &key) {
                let field_name = path.join(".");
                errors.push(Diagnostic::new(
                    format!(
                        "[D133-assign-live-field] присваивание в Live \
                     consume-поле `@.{}` без предшествующего consume — \
                     silent leak. Сначала consume: `@{}.<consume-method>()`, \
                     затем присвойте новое значение.",
                        field_name, field_name
                    ),
                    target.span,
                ));
            }
            self.forget_sub_places(&key);
            self.states.insert(key, VarState::Live);
        }
        true
    }

    /// Mark the place Consumed. Only this one slot is written: a whole
    /// transfer does not walk the type graph below it (a mistaken recursive
    /// or aliased declaration must not loop, a shared sub-record must not be
    /// expanded twice). A read below the place sees the transferred ancestor
    /// (`place_state`, `read_sub_place`); a join copies the ancestor's state
    /// onto the leaf slots the arms already touched (`moved_with_ancestor`).
    pub(super) fn close_place(&mut self, root: &str, path: &[String], _ty: &str, span: Span) {
        self.states
            .insert(Self::place_key(root, path), VarState::Consumed(span));
    }

    /// State a place takes from a strict ancestor that is not Live on this
    /// arm: the outermost moved ancestor closes it, as `place_state` reads it.
    pub(super) fn moved_with_ancestor(
        states: &HashMap<String, VarState>,
        key: &str,
    ) -> Option<VarState> {
        Self::ancestors(key)
            .into_iter()
            .find_map(|ancestor| match states.get(&ancestor)? {
                state @ (VarState::Consumed(_) | VarState::MaybeConsumed(_)) => Some(state.clone()),
                VarState::Live => None,
            })
    }

    /// The place is closed on every path: moved whole, or emptied by its
    /// consume leaves (D133 "empty container", recursively). A leaf without
    /// a slot is untouched, so a join with an arm that left it open is not
    /// closed; a place with no slot of its own is decided by its leaves.
    pub(super) fn closed_on_all_paths(&self, ty: Option<&str>, key: &str) -> bool {
        // A whole move on one branch and a transfer of every leaf on
        // the other leave the root MaybeConsumed. This still bars a
        // later read, but each joined leaf is discharged on both arms.
        // Keep the read check separate from this exit obligation.
        if matches!(self.states.get(key), Some(VarState::Consumed(_))) {
            return true;
        }
        if !self.has_descendants(key) {
            return false;
        }
        let Some(ty) = ty else { return false };
        let Some(fields) = self.type_leaves(ty) else {
            return false;
        };
        !fields.is_empty()
            && fields.iter().all(|field| {
                let child = format!("{key}{SEP}{field}");
                self.closed_on_all_paths(self.field_type(ty, field).as_deref(), &child)
            })
    }

    /// Drop the leaf slots of a rebound root (`declare`, `x = v`, `@f = v`).
    pub(super) fn forget_sub_places(&mut self, root: &str) {
        let prefix = format!("{root}{SEP}");
        self.states.retain(|key, _| !key.starts_with(&prefix));
    }

    /// Read of `root.path` that is not a whole-record use: a plain field
    /// stays readable while a sibling leaf is gone (D133 "empty container"),
    /// but nothing of a record is readable once the record itself was
    /// transferred whole, and a consume leaf is not readable once it is gone.
    pub(super) fn read_sub_place(
        &self,
        root: &str,
        path: &[String],
        span: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some((last, ancestors)) = path.split_last() else {
            return;
        };
        let mut prefix = Vec::new();
        for field in ancestors {
            prefix.push(field.clone());
            let key = Self::place_key(root, &prefix);
            if matches!(
                self.states.get(&key),
                Some(VarState::Consumed(_) | VarState::MaybeConsumed(_))
            ) {
                self.use_slot(&key, &key, None, span, errors);
                return;
            }
        }
        prefix.push(last.clone());
        let key = Self::place_key(root, &prefix);
        let ty = self.place_type(root, &prefix);
        if ty.as_deref().is_some_and(|ty| self.is_must_consume(ty))
            || matches!(
                self.states.get(&key),
                Some(VarState::Consumed(_) | VarState::MaybeConsumed(_))
            )
        {
            self.use_slot(&key, &key, ty.as_deref(), span, errors);
        }
    }

    /// The D131 use check on one slot, with the place's type when known.

    pub(super) fn use_slot(
        &self,
        key: &str,
        display: &str,
        ty: Option<&str>,
        span: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let own = self.states.get(key).cloned();
        match self.slot_state(key, ty) {
            VarState::Consumed(at) => {
                let own_consumed = matches!(own, Some(VarState::Consumed(_)));
                let via = if own_consumed {
                    self.coerce_consumed_via.get(&at)
                } else {
                    None
                };
                let note = match via {
                    Some(method) => format!(
                        "потреблён неявной #coerce-финализацией `{method}()` в вызове \
                         (D429 R7); для чтения без потребления используйте явный \
                         view-метод вместо implicit-коэрсии"
                    ),
                    None => "значение потреблено здесь".to_string(),
                };
                errors.push(
                    Diagnostic::new(
                        format!(
                            "использование потреблённой переменной `{display}` (D131): \
                         её значение отдано consume-вызовом и больше недоступно"
                        ),
                        span,
                    )
                    .with_note_at(note, at),
                );
            }
            VarState::MaybeConsumed(at) => {
                errors.push(
                    Diagnostic::new(
                        format!(
                            "использование, возможно, потреблённой переменной `{display}` \
                         (D131): значение потребляется не на всех путях \
                         выполнения — компилятор не может гарантировать, что \
                         оно ещё доступно"
                        ),
                        span,
                    )
                    .with_note_at("значение потенциально потреблено здесь".to_string(), at),
                );
            }
            VarState::Live => {}
        }
    }
}

/// Only the nearest loop receives a break or continue. These paths may
/// diverge from a branch before its normal fallthrough states are joined.
#[derive(Clone, Default)]
pub(super) struct LoopMoves {
    back: Option<HashMap<String, VarState>>,
    exits: Option<HashMap<String, VarState>>,
}

impl LoopMoves {
    fn add(edge: &mut Option<HashMap<String, VarState>>, now: &HashMap<String, VarState>) {
        *edge = Some(match edge.as_ref() {
            None => now.clone(),
            Some(old) => consume_join(old, old, now),
        });
    }
}

impl ConsumeCtx<'_> {
    pub(super) fn record_loop_edge(&mut self, is_break: bool) {
        let Some(edges) = &mut self.loop_moves else {
            return;
        };
        let edge = if is_break {
            &mut edges.exits
        } else {
            &mut edges.back
        };
        LoopMoves::add(edge, &self.states);
    }

    /// A zero-trip path keeps the old value. An iteration can consume an
    /// existing leaf, or replace a closed record with fresh live leaves.
    /// Use the same join for either direction. Unchanged moves must remain
    /// certain (#325, #2427). Pattern bindings only live inside the body.
    pub(super) fn probe_loop(
        &mut self,
        before: &HashMap<String, VarState>,
        body: &Block,
    ) -> (HashMap<String, VarState>, HashMap<String, VarState>) {
        let outer = self.loop_moves.replace(LoopMoves::default());
        consume_walk_block(self, body, &mut Vec::new());
        if !block_diverges(body) {
            self.record_loop_edge(false);
        }
        let edges = std::mem::replace(&mut self.loop_moves, outer).unwrap_or_default();
        let head = match edges.back {
            Some(back) => consume_join(before, before, &back),
            None => before.clone(),
        };
        let exit = match edges.exits {
            Some(done) => consume_join(before, &head, &done),
            None => head.clone(),
        };
        (head, exit)
    }

    /// The second walk reports diagnostics. Do not forward its control
    /// transfers to the probe of an enclosing loop.
    pub(super) fn walk_iteration(&mut self, body: &Block, errors: &mut Vec<Diagnostic>) {
        let outer = self.loop_moves.take();
        consume_walk_block(self, body, errors);
        self.loop_moves = outer;
    }
}
