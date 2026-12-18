//! String interning.
//!
//! Namespaces, label keys and values, node names and Secret or ConfigMap names repeat
//! across thousands of Pods. Each distinct string is stored once, behind an `Arc<str>`,
//! and every compact object holds a cheap [`Sym`] that points to it.
//!
//! The [`Interner`] belongs to one engine instance (never a global) and is rebuilt on a
//! relist: call [`Interner::purge_unused`] after a relist, or start from a new interner.

use std::borrow::Borrow;
use std::collections::HashSet;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// An interned string: a shared, immutable `Arc<str>`.
///
/// Cloning a `Sym` only increments a reference count. The serde form is a plain string.
/// A `Sym` deserialized with serde (store payloads, model fixtures) is not shared with
/// the interner.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sym(Arc<str>);

impl Sym {
    /// Builds a symbol that is not shared with any interner (tests and fixtures).
    pub fn new(text: &str) -> Self {
        Sym(Arc::from(text))
    }

    /// The text of the symbol.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The shared string itself (a row of a table holds it without a copy).
    pub fn shared(&self) -> Arc<str> {
        Arc::clone(&self.0)
    }
}

impl Default for Sym {
    fn default() -> Self {
        Sym::new("")
    }
}

impl Deref for Sym {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Sym {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Sym {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sym {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<&str> for Sym {
    fn from(text: &str) -> Self {
        Sym::new(text)
    }
}

/// The set of interned strings of one engine instance.
///
/// Not serializable: it is a cache, rebuilt from the objects themselves.
#[derive(Debug, Default)]
pub struct Interner {
    symbols: HashSet<Sym>,
}

impl Interner {
    /// An empty interner.
    pub fn new() -> Self {
        Interner::default()
    }

    /// Returns the shared symbol for `text`, creating it on first use.
    pub fn intern(&mut self, text: &str) -> Sym {
        if let Some(existing) = self.symbols.get(text) {
            return existing.clone();
        }
        let symbol = Sym::new(text);
        self.symbols.insert(symbol.clone());
        symbol
    }

    /// Interns an optional string.
    pub fn intern_opt(&mut self, text: Option<&str>) -> Option<Sym> {
        text.map(|text| self.intern(text))
    }

    /// Number of distinct symbols.
    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    /// Whether the interner holds no symbol.
    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    /// Drops the symbols that no object uses anymore (only the interner holds them).
    /// Returns how many were dropped.
    pub fn purge_unused(&mut self) -> usize {
        let before = self.symbols.len();
        self.symbols
            .retain(|symbol| Arc::strong_count(&symbol.0) > 1);
        before - self.symbols.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_text_gives_the_same_allocation() {
        let mut interner = Interner::new();
        let first = interner.intern("payments");
        let second = interner.intern("payments");
        assert!(Arc::ptr_eq(&first.0, &second.0));
        assert_eq!(interner.len(), 1);
    }

    #[test]
    fn purge_drops_unused_symbols_only() {
        let mut interner = Interner::new();
        let kept = interner.intern("kept");
        drop(interner.intern("dropped"));
        assert_eq!(interner.purge_unused(), 1);
        assert_eq!(interner.len(), 1);
        assert_eq!(kept.as_str(), "kept");
    }
}
