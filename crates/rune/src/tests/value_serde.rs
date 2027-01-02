prelude!();

use serde::de::value::{Error as DeError, I128Deserializer, U128Deserializer};
use serde::de::IntoDeserializer;
use serde::Deserialize;

use crate::support::Error;

/// An integer which doesn't fit in an `i64` is read as a `u64`, instead of
/// becoming a negative number.
#[test]
fn large_integers_round_trip() -> Result<()> {
    let json = "[9223372036854775807,9223372036854775808,18446744073709551615]";
    let value = serde_json::from_str::<Value>(json)?;
    assert_eq!(serde_json::to_string(&value)?, json);

    let values = crate::from_value::<Vec<Value>>(value)?;
    assert_eq!(values[0].as_signed()?, i64::MAX);
    assert_eq!(values[1].as_unsigned()?, i64::MAX as u64 + 1);
    assert_eq!(values[2].as_unsigned()?, u64::MAX);
    Ok(())
}

/// Integers which fit stay signed, whichever type the format reports.
#[test]
fn small_integers_are_signed() -> Result<()> {
    let value = serde_json::from_str::<Value>("[0,42,-1,-9223372036854775808]")?;
    let values = crate::from_value::<Vec<Value>>(value)?;

    for (value, expected) in values.iter().zip([0, 42, -1, i64::MIN]) {
        assert_eq!(value.as_signed()?, expected);
    }

    Ok(())
}

#[test]
fn wide_integers() -> Result<()> {
    fn signed(n: i128) -> Result<Value> {
        let d: I128Deserializer<DeError> = n.into_deserializer();
        Value::deserialize(d).map_err(Error::msg)
    }

    fn unsigned(n: u128) -> Result<Value> {
        let d: U128Deserializer<DeError> = n.into_deserializer();
        Value::deserialize(d).map_err(Error::msg)
    }

    assert_eq!(signed(-1)?.as_signed()?, -1);
    assert_eq!(signed(u64::MAX as i128)?.as_unsigned()?, u64::MAX);
    assert!(signed(u64::MAX as i128 + 1).is_err());
    assert!(signed(i64::MIN as i128 - 1).is_err());

    assert_eq!(unsigned(1)?.as_signed()?, 1);
    assert_eq!(unsigned(u64::MAX as u128)?.as_unsigned()?, u64::MAX);
    assert!(unsigned(u64::MAX as u128 + 1).is_err());
    Ok(())
}

/// A document can hold both kinds of integers, so they have to compare.
#[test]
fn mixed_integers_compare() {
    rune_assert!(5 != u64::MAX);
    rune_assert!(u64::MAX != -1);
    rune_assert!(-1 != u64::MAX);
    rune_assert!(5 == 5u64);
    rune_assert!(-1 < u64::MAX);
    rune_assert!(u64::MAX > -1);
    rune_assert!([5] != [u64::MAX]);

    rune_assert! {
        let values = [u64::MAX, 5, -1, 7u64];
        values.sort();
        values == [-1, 5, 7, u64::MAX]
    };

    rune_assert! {
        let set = std::collections::HashSet::from_iter([5, 5u64, -1, u64::MAX]);
        set.len() == 3 && set.contains(5u64)
    };
}
