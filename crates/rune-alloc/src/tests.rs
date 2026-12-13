#[cfg(feature = "std")]
use core::hash::{BuildHasher, Hasher as _};

use crate::error::Error;
#[cfg(feature = "std")]
use crate::hash_map::{DefaultHashBuilder, RandomState};
use crate::vec::Vec;

#[test]
fn test_vec_macro() -> Result<(), Error> {
    let vec: Vec<u32> = try_vec![1, 2, 3];
    assert_eq!(vec, [1, 2, 3]);

    let vec: Vec<u32> = try_vec![1; 3];
    assert_eq!(vec, [1, 1, 1]);

    let vec: Vec<u32> = try_vec![];
    assert!(vec.is_empty());
    Ok(())
}

/// Without a source of randomness `ahash` seeds its hashers with digits of pi,
/// and anyone can then work out which keys collide.
#[cfg(feature = "std")]
#[test]
fn hashers_are_not_seeded_with_constants() {
    const PI: [u64; 4] = [
        0x243f_6a88_85a3_08d3,
        0x1319_8a2e_0370_7344,
        0xa409_3822_299f_31d0,
        0x082e_fa98_ec4e_6c89,
    ];

    // `RandomState::with_seeds` mixes these into what it is given, so they are
    // mixed in here as well to cancel that out.
    const PI2: [u64; 4] = [
        0x4528_21e6_38d0_1377,
        0xbe54_66cf_34e9_0c6c,
        0xc0ac_29b7_c97c_50dd,
        0x3f84_d5b5_b547_0917,
    ];

    let constant = RandomState::with_seeds(
        PI[0] ^ PI2[0],
        PI[1] ^ PI2[1],
        PI[2] ^ PI2[2],
        PI[3] ^ PI2[3],
    );

    let hash = |mut hasher: crate::hash_map::Hasher| {
        hasher.write_u64(42);
        hasher.finish()
    };

    assert_ne!(
        hash(DefaultHashBuilder::default().build_hasher()),
        hash(constant.build_hasher())
    );
}
