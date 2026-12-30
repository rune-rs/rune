use core::borrow;
use core::cmp;
use core::fmt;
use core::hash;
use core::iter;
use core::ptr;
use core::slice;

use crate as rune;
use crate::alloc::hash_map::{self, HashMap};
use crate::alloc::prelude::*;
use crate::alloc::{self, vec, String, Vec};
use crate::runtime::{
    Dismantle, FromValue, Handover, LazyTableState, ProtocolCaller, RawAnyGuard, Ref, ToValue,
    Value, VmError, Worklist,
};
use crate::sync::Arc;
use crate::Any;

type Map = HashMap<String, Value, LazyTableState>;

/// The largest number of keys which are shared between objects.
///
/// Looking up a shared key by name is a binary search, which is only a match for
/// a hash map while there are few of them. An object with more keys than this is
/// more likely to be a table than something with fields.
pub(crate) const MAX_SHARED_KEYS: usize = 16;

/// The contents of an object which was written out in a script, for as long as
/// it only has the keys it was written with.
///
/// The keys are shared by every object constructed by the same piece of code,
/// and never change. Each object keeps them alive, so it does not depend on the
/// unit which constructed it.
struct Shared {
    /// Sorted keys without duplicates.
    keys: Arc<[String]>,
    /// Where the keys are in the unit which constructed the object. Any other
    /// unit has something else there.
    slot: usize,
    /// A value for each key, or nothing if it has been removed.
    values: Vec<Option<Value>>,
    /// The number of values which are present.
    len: usize,
}

impl Shared {
    #[inline]
    fn position<Q>(&self, k: &Q) -> Option<usize>
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + cmp::Ord,
    {
        self.keys
            .binary_search_by(|key| borrow::Borrow::<Q>::borrow(key).cmp(k))
            .ok()
    }

    /// Build a map with the same contents, which can hold one more key.
    fn to_map(&self) -> alloc::Result<Map> {
        let mut map = HashMap::try_with_capacity_and_hasher(
            self.len.saturating_add(1),
            LazyTableState::default(),
        )?;

        map.hasher().init()?;

        for (key, value) in self.keys.iter().zip(&self.values) {
            if let Some(value) = value {
                map.try_insert(key.try_clone()?, value.clone())?;
            }
        }

        Ok(map)
    }
}

enum Inner {
    Shared(Shared),
    Map(Map),
}

impl Default for Inner {
    #[inline]
    fn default() -> Self {
        Self::Map(HashMap::with_hasher(LazyTableState::default()))
    }
}

/// An iterator over the entries of an [`Object`], see [`Object::iter`].
pub struct Iter<'a> {
    inner: IterKind<'a>,
}

enum IterKind<'a> {
    Shared {
        entries: iter::Zip<slice::Iter<'a, String>, slice::Iter<'a, Option<Value>>>,
        len: usize,
    },
    Map(hash_map::Iter<'a, String, Value>),
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a String, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterKind::Shared { entries, len } => {
                let entry = entries.find_map(|(key, value)| Some((key, value.as_ref()?)))?;
                *len = len.saturating_sub(1);
                Some(entry)
            }
            IterKind::Map(iter) => iter.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match &self.inner {
            IterKind::Shared { len, .. } => *len,
            IterKind::Map(iter) => iter.len(),
        };

        (len, Some(len))
    }
}

impl ExactSizeIterator for Iter<'_> {}

/// A mutable iterator over the entries of an [`Object`], see
/// [`Object::iter_mut`].
pub struct IterMut<'a> {
    inner: IterMutKind<'a>,
}

enum IterMutKind<'a> {
    Shared(iter::Zip<slice::Iter<'a, String>, slice::IterMut<'a, Option<Value>>>),
    Map(hash_map::IterMut<'a, String, Value>),
}

impl<'a> Iterator for IterMut<'a> {
    type Item = (&'a String, &'a mut Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterMutKind::Shared(entries) => {
                entries.find_map(|(key, value)| Some((key, value.as_mut()?)))
            }
            IterMutKind::Map(iter) => iter.next(),
        }
    }
}

/// An owning iterator over the entries of an [`Object`].
///
/// The keys may be shared with other objects, in which case each is copied as it
/// is produced. That can fail.
pub struct IntoIter {
    inner: IntoIterKind,
}

enum IntoIterKind {
    Shared {
        keys: Arc<[String]>,
        values: iter::Enumerate<vec::IntoIter<Option<Value>>>,
        len: usize,
    },
    Map(hash_map::IntoIter<String, Value>),
}

impl Iterator for IntoIter {
    type Item = alloc::Result<(String, Value)>;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IntoIterKind::Shared { keys, values, len } => {
                for (n, value) in values {
                    if let (Some(key), Some(value)) = (keys.get(n), value) {
                        *len = len.saturating_sub(1);
                        return Some(key.try_clone().map(|key| (key, value)));
                    }
                }

                None
            }
            IntoIterKind::Map(iter) => iter.next().map(Ok),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match &self.inner {
            IntoIterKind::Shared { len, .. } => *len,
            IntoIterKind::Map(iter) => iter.len(),
        };

        (len, Some(len))
    }
}

/// Struct representing a dynamic anonymous object.
///
/// # Examples
///
/// ```rune
/// let object = #{foo: 42};
/// object.insert("bar", true);
///
/// assert_eq!(object.len(), 2);
/// assert_eq!(object.get("foo"), Some(42));
/// assert_eq!(object.get("baz"), None);
/// ```
///
/// # Rust Examples
///
/// ```rust
/// use rune::alloc::String;
///
/// let mut object = rune::runtime::Object::new();
/// assert!(object.is_empty());
///
/// object.insert_value(String::try_from("foo")?, 42)?;
/// object.insert_value(String::try_from("bar")?, true)?;
/// assert_eq!(2, object.len());
///
/// assert_eq!(Some(42), object.get_value("foo")?);
/// assert_eq!(Some(true), object.get_value("bar")?);
/// assert_eq!(None::<bool>, object.get_value("baz")?);
/// # Ok::<_, rune::support::Error>(())
/// ```
#[derive(Any, Default)]
#[repr(transparent)]
#[rune(item = ::std::object, dismantle)]
pub struct Object {
    inner: Inner,
}

/// An object is made of the values put into it, and a script can nest one
/// inside another without any bound, so it hands over what it is made of rather
/// than being dropped in place.
impl Dismantle for Object {
    fn dismantle(&mut self, out: &mut Handover<'_>) {
        // The map is emptied rather than walked in place, so that what it holds
        // is handed over in one pass over it.
        match core::mem::take(&mut self.inner) {
            Inner::Shared(shared) => {
                for value in shared.values.into_iter().flatten() {
                    out.push(value);
                }
            }
            Inner::Map(map) => {
                for (_, value) in map {
                    out.push(value);
                }
            }
        }
    }
}

impl Object {
    /// Construct a new object.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = Object::new();
    /// object.insert("Hello", "World");
    /// ```
    #[inline]
    #[rune::function(keep, path = Self::new)]
    pub fn new() -> Self {
        Self {
            inner: Inner::default(),
        }
    }

    /// Construct a new object with the given capacity.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = Object::with_capacity(16);
    /// object.insert("Hello", "World");
    /// ```
    #[inline]
    #[rune::function(keep, path = Self::with_capacity)]
    pub fn with_capacity(capacity: usize) -> alloc::Result<Self> {
        Ok(Self {
            inner: Inner::Map(HashMap::try_with_capacity_and_hasher(
                capacity,
                LazyTableState::default(),
            )?),
        })
    }

    /// Construct an object out of keys which are shared with other objects, and
    /// a value for each of them.
    pub(crate) fn with_keys(
        keys: Arc<[String]>,
        slot: usize,
        values: &mut [Value],
    ) -> alloc::Result<Self> {
        let mut shared = Vec::try_with_capacity(values.len())?;

        for value in values {
            shared.try_push(Some(Value::take(value)))?;
        }

        Ok(Self {
            inner: Inner::Shared(Shared {
                keys,
                slot,
                len: shared.len(),
                values: shared,
            }),
        })
    }

    /// The keys this object shares with others, and which of the keys of its
    /// unit they are.
    #[inline(always)]
    pub(crate) fn shared_keys(&self) -> Option<(&Arc<[String]>, usize)> {
        match &self.inner {
            Inner::Shared(shared) => Some((&shared.keys, shared.slot)),
            Inner::Map(..) => None,
        }
    }

    /// Find where the value of a key is among the shared keys.
    #[inline]
    pub(crate) fn position(&self, key: &str) -> Option<usize> {
        match &self.inner {
            Inner::Shared(shared) => shared.position(key),
            Inner::Map(..) => None,
        }
    }

    /// Get the value at a position returned by [`Object::position`].
    #[inline(always)]
    pub(crate) fn get_at(&self, index: usize) -> Option<&Value> {
        match &self.inner {
            Inner::Shared(shared) => shared.values.get(index)?.as_ref(),
            Inner::Map(..) => None,
        }
    }

    /// Get the value at a position returned by [`Object::position`].
    #[inline(always)]
    pub(crate) fn get_at_mut(&mut self, index: usize) -> Option<&mut Value> {
        match &mut self.inner {
            Inner::Shared(shared) => shared.values.get_mut(index)?.as_mut(),
            Inner::Map(..) => None,
        }
    }

    /// Returns the number of elements in the object.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = Object::with_capacity(16);
    /// object.insert("Hello", "World");
    /// assert_eq!(object.len(), 1);
    /// ```
    #[inline]
    #[rune::function(keep)]
    pub fn len(&self) -> usize {
        match &self.inner {
            Inner::Shared(shared) => shared.len,
            Inner::Map(map) => map.len(),
        }
    }

    /// Returns `true` if the object is empty.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = Object::with_capacity(16);
    /// assert!(object.is_empty());
    /// object.insert("Hello", "World");
    /// assert!(!object.is_empty());
    /// ```
    #[inline]
    #[rune::function(keep)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a reference to the value corresponding to the key.
    #[inline]
    pub fn get<Q>(&self, k: &Q) -> Option<&Value>
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + hash::Hash + cmp::Eq + cmp::Ord,
    {
        match &self.inner {
            Inner::Shared(shared) => shared.values.get(shared.position(k)?)?.as_ref(),
            Inner::Map(map) => map.get(k),
        }
    }

    /// Get the given value at the given index.
    pub fn get_value<Q, T>(&self, k: &Q) -> Result<Option<T>, VmError>
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + hash::Hash + cmp::Eq + cmp::Ord,
        T: FromValue,
    {
        let value = match self.get(k) {
            Some(value) => value.clone(),
            None => return Ok(None),
        };

        Ok(Some(T::from_value(value)?))
    }

    /// Returns a mutable reference to the value corresponding to the key.
    #[inline]
    pub fn get_mut<Q>(&mut self, k: &Q) -> Option<&mut Value>
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + hash::Hash + cmp::Eq + cmp::Ord,
    {
        match &mut self.inner {
            Inner::Shared(shared) => {
                let index = shared.position(k)?;
                shared.values.get_mut(index)?.as_mut()
            }
            Inner::Map(map) => map.get_mut(k),
        }
    }

    /// Returns `true` if the map contains a value for the specified key.
    #[inline]
    pub fn contains_key<Q>(&self, k: &Q) -> bool
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + hash::Hash + cmp::Eq + cmp::Ord,
    {
        self.get(k).is_some()
    }

    /// Removes a key from the map, returning the value at the key if the key
    /// was previously in the map.
    #[inline]
    pub fn remove<Q>(&mut self, k: &Q) -> Option<Value>
    where
        String: borrow::Borrow<Q>,
        Q: ?Sized + hash::Hash + cmp::Eq + cmp::Ord,
    {
        match &mut self.inner {
            Inner::Shared(shared) => {
                let index = shared.position(k)?;
                let value = shared.values.get_mut(index)?.take()?;
                shared.len = shared.len.saturating_sub(1);
                Some(value)
            }
            Inner::Map(map) => map.remove(k),
        }
    }

    /// Inserts a key-value pair into the dynamic object, converting it as
    /// necessary through the [`ToValue`] trait.
    #[inline]
    pub fn insert_value<T>(&mut self, k: String, v: T) -> Result<(), VmError>
    where
        T: ToValue,
    {
        // Any value which was already there is taken apart rather than dropped
        // in place. A native function has no worklist of its own to do that
        // over, so it gets one which is empty - which costs nothing until it is
        // handed a value made of other values.
        if let Some(old) = self.insert(k, v.to_value()?)? {
            Worklist::new().dismantle(old);
        }

        Ok(())
    }

    /// Inserts a key-value pair into the map.
    ///
    /// If the map did not have this key present, `None` is returned.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let map = #{};
    /// assert_eq!(map.insert("a", 1), None);
    /// assert_eq!(map.is_empty(), false);
    ///
    /// map.insert("b", 2);
    /// assert_eq!(map.insert("b", 3), Some(2));
    /// assert_eq!(map["b"], 3);
    /// ```
    #[inline]
    #[rune::function(keep, path = Self::insert)]
    pub fn insert(&mut self, k: String, v: Value) -> alloc::Result<Option<Value>> {
        if let Inner::Shared(shared) = &mut self.inner {
            if let Some(slot) = shared
                .position(k.as_str())
                .and_then(|index| shared.values.get_mut(index))
            {
                let old = slot.replace(v);

                if old.is_none() {
                    shared.len = shared.len.saturating_add(1);
                }

                return Ok(old);
            }

            // The keys are shared, so one cannot be added to them.
            self.inner = Inner::Map(shared.to_map()?);
        }

        let Inner::Map(map) = &mut self.inner else {
            return Ok(None);
        };

        map.hasher().init()?;
        map.try_insert(k, v)
    }

    /// Take every value in the object apart rather than dropping them where
    /// they are - see [`Worklist::dismantle`].
    pub(crate) fn dismantle(&mut self, work: &mut Worklist) {
        work.dismantle_all(self.iter_mut().map(|(_, value)| value));
        self.clear();
    }

    /// Clears the object, removing all key-value pairs. Keeps the allocated
    /// memory for reuse.
    #[inline]
    pub fn clear(&mut self) {
        match &mut self.inner {
            Inner::Shared(shared) => {
                for value in &mut shared.values {
                    *value = None;
                }

                shared.len = 0;
            }
            Inner::Map(map) => map.clear(),
        }
    }

    /// Clears the object, removing all key-value pairs. Keeps the allocated
    /// memory for reuse.
    ///
    /// The values are taken apart rather than dropped where they are - see
    /// `Object::dismantle`.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = #{a: 1, b: 2};
    /// object.clear();
    /// assert!(object.is_empty());
    /// ```
    #[inline]
    #[rune::function(keep, path = Self::clear)]
    pub(crate) fn rune_clear(&mut self) {
        self.dismantle(&mut Worklist::new());
    }

    /// An iterator visiting all key-value pairs in arbitrary order.
    /// The iterator element type is `(&'a String, &'a Value)`.
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            inner: match &self.inner {
                Inner::Shared(shared) => IterKind::Shared {
                    entries: shared.keys.iter().zip(shared.values.iter()),
                    len: shared.len,
                },
                Inner::Map(map) => IterKind::Map(map.iter()),
            },
        }
    }

    /// An iterator visiting all keys in arbitrary order.
    /// The iterator element type is `&'a String`.
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &String> {
        self.iter().map(|(key, _)| key)
    }

    /// An iterator visiting all values in arbitrary order.
    /// The iterator element type is `&'a Value`.
    pub fn values(&self) -> impl ExactSizeIterator<Item = &Value> {
        self.iter().map(|(_, value)| value)
    }

    /// An iterator visiting all key-value pairs in arbitrary order,
    /// with mutable references to the values.
    ///
    /// The iterator element type is `(&'a String, &'a mut Value)`.
    pub fn iter_mut(&mut self) -> IterMut<'_> {
        IterMut {
            inner: match &mut self.inner {
                Inner::Shared(shared) => {
                    IterMutKind::Shared(shared.keys.iter().zip(shared.values.iter_mut()))
                }
                Inner::Map(map) => IterMutKind::Map(map.iter_mut()),
            },
        }
    }

    /// An iterator visiting all keys and values in arbitrary order.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = #{a: 1, b: 2, c: 3};
    /// let vec = [];
    ///
    /// for key in object.iter() {
    ///     vec.push(key);
    /// }
    ///
    /// vec.sort_by(|a, b| a.0.cmp(b.0));
    /// assert_eq!(vec, [("a", 1), ("b", 2), ("c", 3)]);
    /// ```
    #[rune::function(keep, path = Self::iter)]
    pub fn rune_iter(this: Ref<Self>) -> RuneIter {
        // SAFETY: we're holding onto the related reference guard, and making
        // sure that it's dropped after the iterator.
        let iter = unsafe { (*ptr::from_ref::<Self>(&this)).iter() };
        let (_, guard) = Ref::into_raw(this);
        RuneIter { iter, guard }
    }

    /// An iterator visiting all keys in arbitrary order.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = #{a: 1, b: 2, c: 3};
    /// let vec = [];
    ///
    /// for key in object.keys() {
    ///     vec.push(key);
    /// }
    ///
    /// vec.sort_by(|a, b| a.cmp(b));
    /// assert_eq!(vec, ["a", "b", "c"]);
    /// ```
    #[rune::function(keep, path = Self::keys)]
    pub fn rune_keys(this: Ref<Self>) -> RuneIterKeys {
        // SAFETY: we're holding onto the related reference guard, and making
        // sure that it's dropped after the iterator.
        let iter = unsafe { (*ptr::from_ref::<Self>(&this)).iter() };
        let (_, guard) = Ref::into_raw(this);
        RuneIterKeys { iter, guard }
    }

    /// An iterator visiting all values in arbitrary order.
    ///
    /// # Examples
    ///
    /// ```rune
    /// let object = #{a: 1, b: 2, c: 3};
    /// let vec = [];
    ///
    /// for key in object.values() {
    ///     vec.push(key);
    /// }
    ///
    /// vec.sort_by(|a, b| a.cmp(b));
    /// assert_eq!(vec, [1, 2, 3]);
    /// ```
    #[rune::function(keep, path = Self::values)]
    pub fn rune_values(this: Ref<Self>) -> RuneValues {
        // SAFETY: we're holding onto the related reference guard, and making
        // sure that it's dropped after the iterator.
        let iter = unsafe { (*ptr::from_ref::<Self>(&this)).iter() };
        let (_, guard) = Ref::into_raw(this);
        RuneValues { iter, guard }
    }

    pub(crate) fn partial_eq_with(
        a: &Self,
        b: &Self,
        caller: &mut dyn ProtocolCaller,
    ) -> Result<bool, VmError> {
        if a.len() != b.len() {
            return Ok(false);
        }

        for (k1, v1) in a.iter() {
            let Some(v2) = b.get(k1) else {
                return Ok(false);
            };

            if !Value::partial_eq_with(v1, v2, caller)? {
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub(crate) fn eq_with(
        a: &Self,
        b: &Self,
        eq: fn(&Value, &Value, &mut dyn ProtocolCaller) -> Result<bool, VmError>,
        caller: &mut dyn ProtocolCaller,
    ) -> Result<bool, VmError> {
        if a.len() != b.len() {
            return Ok(false);
        }

        for (key, a) in a.iter() {
            let Some(b) = b.get(key) else {
                return Ok(false);
            };

            if !eq(a, b, caller)? {
                return Ok(false);
            }
        }

        Ok(true)
    }
}

impl TryClone for Object {
    fn try_clone(&self) -> alloc::Result<Self> {
        Ok(Self {
            inner: match &self.inner {
                Inner::Shared(shared) => Inner::Shared(Shared {
                    keys: shared.keys.clone(),
                    slot: shared.slot,
                    values: shared.values.try_clone()?,
                    len: shared.len,
                }),
                Inner::Map(map) => Inner::Map(map.try_clone()?),
            },
        })
    }
}

impl<'a> IntoIterator for &'a Object {
    type Item = (&'a String, &'a Value);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Object {
    type Item = (&'a String, &'a mut Value);
    type IntoIter = IterMut<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl IntoIterator for Object {
    type Item = alloc::Result<(String, Value)>;
    type IntoIter = IntoIter;

    /// Creates a consuming iterator, that is, one that moves each key-value
    /// pair out of the object in arbitrary order. The object cannot be used
    /// after calling this.
    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: match self.inner {
                Inner::Shared(shared) => IntoIterKind::Shared {
                    keys: shared.keys,
                    values: shared.values.into_iter().enumerate(),
                    len: shared.len,
                },
                Inner::Map(map) => IntoIterKind::Map(map.into_iter()),
            },
        }
    }
}

impl fmt::Debug for Object {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// An iterator over the entries of an object.
///
/// # Examples
///
/// ```rune
/// let object = #{a: 1, b: 2};
///
/// let out = object.iter().collect::<Vec>();
/// out.sort();
/// assert_eq!(out, [("a", 1), ("b", 2)]);
/// ```
#[derive(Any)]
#[rune(item = ::std::object, name = Iter, dismantle)]
pub struct RuneIter {
    iter: Iter<'static>,
    guard: RawAnyGuard,
}

/// The object is kept alive through a guard rather than through a slot, so
/// taking the iterator apart releases the guard and hands the object over.
impl Dismantle for RuneIter {
    fn dismantle(&mut self, out: &mut Handover<'_>) {
        out.consume_ref(&mut self.guard);
    }
}

impl RuneIter {
    #[rune::function(instance, keep, protocol = NEXT)]
    pub fn next(&mut self) -> Result<Option<(String, Value)>, VmError> {
        let Some((key, value)) = self.iter.next() else {
            return Ok(None);
        };

        let key = key.try_clone()?;
        Ok(Some((key, value.clone())))
    }

    #[rune::function(instance, keep, protocol = SIZE_HINT)]
    pub fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }

    #[rune::function(instance, keep, protocol = LEN)]
    pub fn len(&self) -> usize {
        self.iter.len()
    }
}

impl iter::Iterator for RuneIter {
    type Item = Result<(String, Value), VmError>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match RuneIter::next(self) {
            Ok(Some(value)) => Some(Ok(value)),
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }
}

/// An iterator over the keys of an object.
///
/// # Examples
///
/// ```rune
/// let object = #{a: 1, b: 2};
///
/// let out = object.keys().collect::<Vec>();
/// out.sort();
/// assert_eq!(out, ["a", "b"]);
/// ```
#[derive(Any)]
#[rune(item = ::std::object, name = Keys, dismantle)]
pub struct RuneIterKeys {
    iter: Iter<'static>,
    guard: RawAnyGuard,
}

/// The object is kept alive through a guard rather than through a slot, so
/// taking the iterator apart releases the guard and hands the object over.
impl Dismantle for RuneIterKeys {
    fn dismantle(&mut self, out: &mut Handover<'_>) {
        out.consume_ref(&mut self.guard);
    }
}

impl RuneIterKeys {
    #[rune::function(instance, keep, protocol = NEXT)]
    pub fn next(&mut self) -> Result<Option<String>, VmError> {
        let Some((key, _)) = self.iter.next() else {
            return Ok(None);
        };

        let key = key.try_clone()?;
        Ok(Some(key))
    }

    #[rune::function(instance, keep, protocol = SIZE_HINT)]
    pub fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }

    #[rune::function(instance, keep, protocol = LEN)]
    pub fn len(&self) -> usize {
        self.iter.len()
    }
}

impl iter::Iterator for RuneIterKeys {
    type Item = Result<String, VmError>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match RuneIterKeys::next(self) {
            Ok(Some(value)) => Some(Ok(value)),
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }
}

/// An iterator over the values of an object.
///
/// # Examples
///
/// ```rune
/// let object = #{a: 1, b: 2};
///
/// let out = object.values().collect::<Vec>();
/// out.sort();
/// assert_eq!(out, [1, 2]);
/// ```
#[derive(Any)]
#[rune(item = ::std::object, name = Values, dismantle)]
pub struct RuneValues {
    iter: Iter<'static>,
    guard: RawAnyGuard,
}

/// The object is kept alive through a guard rather than through a slot, so
/// taking the iterator apart releases the guard and hands the object over.
impl Dismantle for RuneValues {
    fn dismantle(&mut self, out: &mut Handover<'_>) {
        out.consume_ref(&mut self.guard);
    }
}

impl RuneValues {
    #[rune::function(instance, keep, protocol = NEXT)]
    pub fn next(&mut self) -> Result<Option<Value>, VmError> {
        let Some((_, value)) = self.iter.next() else {
            return Ok(None);
        };

        Ok(Some(value.clone()))
    }

    #[rune::function(instance, keep, protocol = SIZE_HINT)]
    pub fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }

    #[rune::function(instance, keep, protocol = LEN)]
    pub fn len(&self) -> usize {
        self.iter.len()
    }
}

impl iter::Iterator for RuneValues {
    type Item = Result<Value, VmError>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match RuneValues::next(self) {
            Ok(Some(value)) => Some(Ok(value)),
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }
}
