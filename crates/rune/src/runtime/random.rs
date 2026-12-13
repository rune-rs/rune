//! The random state behind the hashing scripts perform.

use core::cell::OnceCell;
use core::fmt;
use core::hash::{BuildHasher, Hasher as _};
use core::num::NonZeroU64;
use core::sync::atomic::Ordering;

#[cfg(target_has_atomic = "64")]
use core::sync::atomic::AtomicU64 as Counter;
// Four billion tables is within reach of a machine which lives for a long time,
// so this is only used where there is nothing wider.
#[cfg(not(target_has_atomic = "64"))]
use core::sync::atomic::AtomicUsize as Counter;

use crate::alloc;
use crate::alloc::hash_map::{Hasher, RandomState};
use crate::runtime::{env, VmError, VmErrorKind};
use crate::sync::Arc;

/// What is being keyed, which is hashed along with the root so that no two uses
/// of it can end up with the same keys.
#[derive(Clone, Copy)]
enum Domain {
    /// The function `std::ops::hash`.
    Hash = 0,
    /// A table.
    Table = 1,
}

/// How the root keys of a [`RandomSource`] are chosen.
#[derive(Clone, Copy)]
enum Seed {
    Random,
    Fixed(u64),
}

/// The random state of a virtual machine.
///
/// Constructing a machine neither allocates nor fails, so this starts out as
/// nothing but how to seed the source, which is set up once it is needed.
#[derive(Clone)]
pub(crate) struct VmRandom {
    seed: Seed,
    source: OnceCell<Arc<RandomSource>>,
}

impl VmRandom {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            seed: Seed::Random,
            source: OnceCell::new(),
        }
    }

    #[inline]
    pub(crate) const fn seeded(seed: u64) -> Self {
        Self {
            seed: Seed::Fixed(seed),
            source: OnceCell::new(),
        }
    }

    /// Get the source, setting it up if this is the first use of it.
    #[inline]
    pub(crate) fn source(&self) -> alloc::Result<&Arc<RandomSource>> {
        if let Some(source) = self.source.get() {
            return Ok(source);
        }

        let source = Arc::try_new(RandomSource::new(self.seed))?;
        Ok(self.source.get_or_init(move || source))
    }

    /// Get a state which is backed by the same source as this one.
    ///
    /// Cloning only does that once the source has been set up.
    #[inline]
    pub(crate) fn share(&self) -> alloc::Result<Self> {
        self.source()?;
        Ok(self.clone())
    }
}

impl From<Arc<RandomSource>> for VmRandom {
    #[inline]
    fn from(source: Arc<RandomSource>) -> Self {
        Self {
            seed: Seed::Random,
            source: OnceCell::from(source),
        }
    }
}

/// Deliberately says nothing about the seed.
impl fmt::Debug for VmRandom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmRandom").finish_non_exhaustive()
    }
}

/// The source of the keys used for hashing, shared between a machine and every
/// machine it gives rise to.
pub(crate) struct RandomSource {
    /// Never used to hash something a script has a say in, only to derive other
    /// keys.
    root: RandomState,
    /// The keys of `std::ops::hash`. Scripts see the hashes these produce, so
    /// they are not used for anything else.
    hash: RandomState,
    /// The number of tables which have been keyed.
    tables: Counter,
}

impl RandomSource {
    fn new(seed: Seed) -> Self {
        let root = match seed {
            // This hashes a process-wide seed and counter, so it is as random
            // as that seed is without asking the operating system every time.
            Seed::Random => RandomState::new(),
            Seed::Fixed(seed) => expand(seed),
        };

        let hash = derive_state(&root, Domain::Hash, 0);

        Self {
            root,
            hash,
            tables: Counter::new(0),
        }
    }

    /// The keys of `std::ops::hash`.
    #[inline]
    pub(crate) fn hash_state(&self) -> &RandomState {
        &self.hash
    }

    /// Get keys for a new table, which are different every time.
    #[inline]
    pub(crate) fn table_state(&self) -> RandomState {
        derive_state(&self.root, Domain::Table, self.next_table())
    }

    /// Get the number of a new table, which is different every time.
    #[inline]
    fn next_table(&self) -> u64 {
        #[allow(clippy::unnecessary_cast)]
        let n = self.tables.fetch_add(1, Ordering::Relaxed) as u64;
        n
    }
}

/// Get keys for a table which is about to be constructed.
///
/// These come from the machine which is running, or if there is none from the
/// process.
pub(crate) fn table_state() -> alloc::Result<RandomState> {
    env::random(|random| match random {
        Some(random) => Ok(random.source()?.table_state()),
        None => Ok(RandomState::new()),
    })
}

/// Keys for a table which can be constructed without any, and gets them before
/// its first entry.
///
/// Getting keys can fail and uses up a number of the machine, neither of which
/// should happen to a table which never holds anything.
///
/// Scripts make a lot of small objects, and a [`RandomState`] in each makes them
/// measurably slower to construct. So this only stores two keys, one of which is
/// never zero so that there being none takes no room.
#[derive(Default, Clone)]
pub(crate) struct LazyTableState {
    keys: OnceCell<(NonZeroU64, u64)>,
}

impl LazyTableState {
    /// Make sure that there are keys, which has to be done before anything is
    /// inserted into the table.
    #[inline]
    pub(crate) fn init(&self) -> alloc::Result<()> {
        if self.keys.get().is_none() {
            let [a, b] = env::random(|random| match random {
                Some(random) => {
                    let source = random.source()?;
                    let n = source.next_table();
                    Ok::<_, alloc::Error>(derive(&source.root, Domain::Table, n))
                }
                None => Ok(derive(&RandomState::new(), Domain::Table, 0)),
            })?;

            let a = NonZeroU64::new(a).unwrap_or(NonZeroU64::MIN);
            self.keys.get_or_init(move || (a, b));
        }

        Ok(())
    }
}

impl BuildHasher for LazyTableState {
    type Hasher = Hasher;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        // Without keys the table is empty, so any hash fails to find what is
        // looked for.
        let (a, b) = match self.keys.get() {
            Some(&(a, b)) => (a.get(), b),
            None => (0, 0),
        };

        // This is documented to cope with being given the same key twice.
        RandomState::with_seeds(a, b, a, b).build_hasher()
    }
}

/// Get the keys of `std::ops::hash` for the machine which is running.
pub(crate) fn hash_state() -> Result<RandomState, VmError> {
    env::random(|random| match random {
        Some(random) => Ok(random.source()?.hash_state().clone()),
        None => Err(VmError::new(VmErrorKind::MissingInterfaceEnvironment)),
    })
}

/// Derive keys by hashing with the root, so that knowing some of them does not
/// tell what the root or any others are.
#[inline]
fn derive<const N: usize>(root: &RandomState, domain: Domain, n: u64) -> [u64; N] {
    let mut hasher = root.build_hasher();
    hasher.write_u64(domain as u64);
    hasher.write_u64(n);

    core::array::from_fn(|lane| {
        let mut hasher = hasher.clone();
        hasher.write_u64(lane as u64);
        hasher.finish()
    })
}

fn derive_state(root: &RandomState, domain: Domain, n: u64) -> RandomState {
    let [a, b, c, d] = derive(root, domain, n);
    RandomState::with_seeds(a, b, c, d)
}

/// Expand a seed into root keys using SplitMix64.
///
/// `RandomState::with_seed` looks like it would do, but mixes in the seed of the
/// process.
fn expand(seed: u64) -> RandomState {
    let mut state = seed;

    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };

    RandomState::with_seeds(next(), next(), next(), next())
}

#[cfg(test)]
mod tests {
    use core::hash::{BuildHasher, Hasher as _};

    use crate::alloc;
    use crate::alloc::hash_map::RandomState;

    use super::{LazyTableState, RandomSource, VmRandom};

    /// Hash something with the given keys, which tells two sets of keys apart.
    fn probe(state: &RandomState) -> u64 {
        let mut hasher = state.build_hasher();
        hasher.write_u64(42);
        hasher.finish()
    }

    /// The hash function's keys followed by those of a few tables.
    fn probes(random: &VmRandom) -> alloc::Result<[u64; 4]> {
        let source = random.source()?;

        Ok([
            probe(source.hash_state()),
            probe(&source.table_state()),
            probe(&source.table_state()),
            probe(&source.table_state()),
        ])
    }

    /// A function which is sent to another thread brings the source with it.
    #[test]
    fn a_source_can_be_shared_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RandomSource>();
    }

    /// Hashes made by `std::ops::hash` are handed to scripts, so if a table used
    /// the same keys they would tell which values collide in it. And if two
    /// tables did, what collides in one would collide in the other.
    #[test]
    fn every_use_has_keys_of_its_own() -> alloc::Result<()> {
        for random in [VmRandom::new(), VmRandom::seeded(0), VmRandom::seeded(7)] {
            let probes = probes(&random)?;

            for (n, a) in probes.iter().enumerate() {
                assert!(!probes.iter().skip(n + 1).any(|b| a == b), "{probes:?}");
            }
        }

        Ok(())
    }

    /// A seed decides every key, and nothing else does.
    #[test]
    fn a_seed_decides_the_keys() -> alloc::Result<()> {
        assert_eq!(probes(&VmRandom::seeded(7))?, probes(&VmRandom::seeded(7))?);

        assert_ne!(probes(&VmRandom::seeded(7))?, probes(&VmRandom::seeded(8))?);

        assert_ne!(probes(&VmRandom::new())?, probes(&VmRandom::new())?);
        Ok(())
    }

    /// Sharing draws from the same counter. If it started over, a machine and
    /// one it gave rise to would key their tables the same way.
    #[test]
    fn sharing_does_not_repeat_keys() -> alloc::Result<()> {
        let random = VmRandom::seeded(7);
        let shared = random.share()?;

        let a = probes(&random)?;
        let b = probes(&shared)?;

        assert_eq!(a[0], b[0]);
        assert!(!a[1..].iter().any(|a| b[1..].contains(a)));
        Ok(())
    }

    /// Tables which are filled outside of a machine have nothing to draw on, but
    /// still should not be keyed alike. A copy holds entries placed by the keys
    /// of the original, so it has to have the same ones.
    #[test]
    fn a_lazy_table_has_keys_of_its_own() -> alloc::Result<()> {
        let probe = |state: &LazyTableState| state.hash_one(42);

        let a = LazyTableState::default();
        let b = LazyTableState::default();
        a.init()?;
        b.init()?;
        assert_ne!(probe(&a), probe(&b));

        let before = probe(&a);
        a.init()?;
        assert_eq!(before, probe(&a));
        assert_eq!(before, probe(&a.clone()));
        Ok(())
    }

    /// Every object pays for this, whether or not there is anything in it.
    #[test]
    fn a_lazy_table_state_is_two_keys() {
        assert_eq!(size_of::<LazyTableState>(), size_of::<[u64; 2]>());
    }

    /// A seed printed by accident is a seed given away.
    #[test]
    fn debugging_does_not_show_the_seed() -> alloc::Result<()> {
        let random = VmRandom::seeded(7).share()?;
        let string = rust_alloc::format!("{random:?}");
        assert_eq!(string, "VmRandom { .. }");
        Ok(())
    }
}
