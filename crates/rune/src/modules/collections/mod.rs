//! Dynamic collections.

pub(crate) mod hash_map;
pub(crate) use hash_map::HashMap;

pub(crate) mod hash_set;
pub(crate) use hash_set::HashSet;

pub(crate) mod vec_deque;
pub(crate) use vec_deque::VecDeque;

use crate as rune;
use crate::{ContextError, Module};

/// Module defining collections.
///
/// # Examples
///
/// ```rune
/// use std::collections::{HashMap, HashSet, VecDeque};
///
/// let map = HashMap::from_iter([("a", 1)]);
/// let set = HashSet::from_iter([1, 2]);
/// let deque = VecDeque::from::<Vec>([1, 2, 3]);
///
/// assert_eq!(map.len(), 1);
/// assert_eq!(set.len(), 2);
/// assert_eq!(deque.len(), 3);
/// ```
#[rune::module(::std::collections)]
pub fn module() -> Result<Module, ContextError> {
    let mut m = Module::from_meta(self::module__meta)?;

    m.reexport(
        ["HashMap"],
        rune::item!(::std::collections::hash_map::HashMap),
    )?;

    m.reexport(
        ["HashSet"],
        rune::item!(::std::collections::hash_set::HashSet),
    )?;

    m.reexport(
        ["VecDeque"],
        rune::item!(::std::collections::vec_deque::VecDeque),
    )?;

    Ok(m)
}
