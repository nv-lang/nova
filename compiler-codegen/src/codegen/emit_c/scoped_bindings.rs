// SPDX-License-Identifier: MIT OR Apache-2.0

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

pub(super) struct ScopeMark {
    offset: usize,
    depth: usize,
}

/// The current lexical environment plus the writes needed to undo its scopes.
#[derive(Clone, Debug)]
pub(crate) struct ScopedBindings<V> {
    entries: HashMap<String, V>,
    undo: Vec<(String, Option<V>)>,
    depth: usize,
}

impl<V> Default for ScopedBindings<V> {
    fn default() -> Self {
        Self { entries: HashMap::new(), undo: Vec::new(), depth: 0 }
    }
}

impl<V: Clone> ScopedBindings<V> {
    pub(super) fn begin_scope(&mut self) -> ScopeMark {
        let mark = ScopeMark { offset: self.undo.len(), depth: self.depth };
        self.depth += 1;
        mark
    }

    pub(super) fn restore(&mut self, mark: ScopeMark) {
        while self.undo.len() > mark.offset {
            let (name, previous) = self.undo.pop().expect("scope has a pending write");
            match previous {
                Some(value) => { self.entries.insert(name, value); }
                None => { self.entries.remove(&name); }
            }
        }
        self.depth = mark.depth;
    }

    pub(crate) fn get<Q>(&self, name: &Q) -> Option<&V>
    where
        String: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.get(name)
    }

    pub(crate) fn contains_key<Q>(&self, name: &Q) -> bool
    where
        String: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.contains_key(name)
    }

    pub(crate) fn insert(&mut self, name: String, value: V) -> Option<V> {
        if self.depth == 0 {
            return self.entries.insert(name, value);
        }
        let previous = self.entries.insert(name.clone(), value);
        self.undo.push((name, previous.clone()));
        previous
    }

    pub(crate) fn remove<Q>(&mut self, name: &Q) -> Option<V>
    where
        String: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if self.depth == 0 {
            return self.entries.remove(name);
        }
        let (key, previous) = self.entries.remove_entry(name)?;
        self.undo.push((key, Some(previous.clone())));
        Some(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::ScopedBindings;

    #[test]
    fn nested_scopes_restore_inserted_replaced_and_removed_bindings() {
        let mut bindings = ScopedBindings::default();
        bindings.insert("shadow".into(), "outer");
        bindings.insert("ref".into(), "outer ref");

        let outer = bindings.begin_scope();
        assert_eq!(bindings.insert("shadow".into(), "inner"), Some("outer"));
        assert_eq!(bindings.remove("ref"), Some("outer ref"));

        let inner = bindings.begin_scope();
        bindings.remove("shadow");
        bindings.insert("shadow".into(), "nested");
        bindings.insert("local".into(), "nested local");
        bindings.insert("ref".into(), "nested ref");
        bindings.restore(inner);

        assert_eq!(bindings.get("shadow"), Some(&"inner"));
        assert!(!bindings.contains_key("local"));
        assert!(!bindings.contains_key("ref"));

        bindings.restore(outer);
        assert_eq!(bindings.get("shadow"), Some(&"outer"));
        assert_eq!(bindings.get("ref"), Some(&"outer ref"));
        assert!(!bindings.contains_key("local"));
        assert!(bindings.undo.is_empty());
    }
}
