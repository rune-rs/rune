prelude!();

use VmErrorKind::*;

#[test]
fn test_range_iter() {
    let values: Vec<i64> = rune! {
        use std::iter::range;

        range(0, 100).map(|n| n * 2).filter(|n| n % 3 == 0).collect::<Vec>()
    };

    assert_eq!(
        values,
        (0..100)
            .map(|n| n * 2)
            .filter(|n| n % 3 == 0)
            .collect::<Vec<i64>>()
    );
}

#[test]
fn test_rev() {
    let values: Vec<i64> = rune! {
        use std::iter::range;

        range(0, 100).map(|n| n * 2).filter(|n| n % 3 == 0).rev().collect::<Vec>()
    };

    let expected = (0..100)
        .map(|n| n * 2)
        .filter(|n| n % 3 == 0)
        .rev()
        .collect::<Vec<i64>>();

    assert_eq!(values, expected);
}

#[test]
fn test_next_back() {
    let _: () = rune! {
        const SOURCE = [1, 2, 3, "foo"];

        let it = SOURCE.iter().rev();
        let v = Vec::new();

        while let Some(n) = it.next_back() {
            v.push(n);
        }

        assert_eq!(v, SOURCE);
    };
}

#[test]
fn test_object_rev_error() {
    assert_vm_error!(
        "#{}.iter().rev()",
        MissingInstanceFunction { hash: rune::hash!(::std::object::Iter.rev), .. } => {
        }
    );
}

#[test]
fn test_chain() {
    let values: Vec<i64> = rune! {
        [1, 2].iter().rev().chain([3, 4].iter()).collect::<Vec>()
    };

    assert_eq!(values, vec![2, 1, 3, 4])
}

#[test]
fn test_enumerate() {
    let values: Vec<(i64, i64)> = rune! {
        let it = [1, 2].iter().rev().chain([3, 4].iter()).enumerate();
        assert_eq!(it.next_back(), Some((3, 4)));
        it.collect::<Vec>()
    };

    assert_eq!(values, vec![(0, 2), (1, 1), (2, 3)])
}

#[test]
fn test_option_iter() {
    let values: Vec<i64> = rune! {
        Some(1).iter().chain(None.iter()).chain(Some(3).iter()).collect::<Vec>()
    };

    assert_eq!(values, vec![1, 3])
}

#[test]
fn test_peekable_take() {
    let actual: Vec<i64> = rune! {
        use std::iter::range;

        let it = range(1, 100).take(40).peekable();
        let out = [];

        while let Some(n) = it.next() {
            out.push(n);

            if it.peek().is_some() {
                out.push(0);
            }
        }

        out
    };

    let mut it = (1..100).take(40).peekable();
    let mut expected = Vec::new();

    while let Some(n) = it.next() {
        expected.push(n);
        expected.extend(it.peek().map(|_| 0));
    }

    assert_eq!(actual, expected);
}

#[test]
fn test_flat_map() {
    let actual: Vec<i64> = rune! {
        use std::iter::range;

        let it = range(1, 10).flat_map(|n| range(1, n + 1));

        let out = [];

        while let (Some(a), Some(b)) = (it.next(), it.next_back()) {
            out.push(a);
            out.push(b);
        }

        out
    };

    let mut it = (1..10).flat_map(|n| 1..=n);
    let mut expected = Vec::new();

    while let (Some(a), Some(b)) = (it.next(), it.next_back()) {
        expected.push(a);
        expected.push(b);
    }

    assert_eq!(actual, expected);
}

/// An iterator over a deque reports what is left of it without consuming
/// itself, so it can be collected and adapted like every other one.
///
/// `SIZE_HINT` and `LEN` took the iterator by value, which took it out of the
/// value they were called on, so anything which asks for the size before
/// walking - `collect`, and every adapter which collects - failed.
#[test]
fn deque_iter_is_not_consumed_by_its_size() {
    let values: Vec<i64> = rune! {
        use std::collections::VecDeque;

        let deque = VecDeque::new();
        deque.push_back(1);
        deque.push_back(2);
        deque.push_front(0);
        deque.iter().collect::<Vec>()
    };

    assert_eq!(values, [0, 1, 2]);

    let values: Vec<i64> = rune! {
        use std::collections::VecDeque;

        let deque = VecDeque::new();
        deque.push_back(1);
        deque.push_back(2);
        deque.iter().map(|v| v * 2).rev().collect::<Vec>()
    };

    assert_eq!(values, [4, 2]);

    // Asking twice hands back the same answer, since neither question takes
    // anything away from the iterator.
    let values: Vec<i64> = rune! {
        use std::collections::VecDeque;

        let deque = VecDeque::new();
        deque.push_back(1);
        deque.push_back(2);

        let it = deque.iter();
        let a = it.len();
        let b = it.len();
        let c = it.next().unwrap();
        let d = it.len();
        [a, b, c, d]
    };

    assert_eq!(values, [2, 2, 1, 1]);
}

/// Registering the `LEN` protocol alone does not give a script a `len` method,
/// so without `ExactSizeIterator` on the slice iterator the call is a missing
/// instance function.
#[test]
fn the_slice_iterator_knows_how_many_values_are_left() {
    let values: Vec<i64> = rune! {
        let it = [1, 2, 3].iter();
        let a = it.len();
        it.next();
        let b = it.len();
        it.next_back();
        let c = it.len();
        it.next();
        let d = it.len();
        it.next();
        [a, b, c, d, it.len()]
    };

    assert_eq!(values, [3, 2, 1, 0, 0]);
}

/// `Iterator::nth` consumes every preceding element, so an out-of-bounds or
/// overflowing call leaves the slice iterator empty.
#[test]
fn slice_iter_nth_consumes_when_out_of_bounds() {
    let values: Vec<(Option<i64>, usize, Option<i64>)> = rune! {
        let a = [1, 2, 3].iter();
        let first = (a.nth(10), a.len(), a.next());

        let b = [1, 2, 3].iter();
        let second = (b.nth(u64::MAX), b.len(), b.next());

        let c = [1, 2, 3].iter();
        c.next_back();
        let third = (c.nth(2), c.len(), c.next());

        [first, second, third]
    };

    assert_eq!(values, [(None, 0, None), (None, 0, None), (None, 0, None)]);
}

/// The length of a range iterator is the number of values that it still returns.
#[test]
fn range_iterators_report_exact_len() {
    let values: Vec<u64> = rune! {
        let exhausted = (0..=2).iter();
        while let Some(_) = exhausted.next() {}

        let exhausted_back = (0..=2).iter();
        while let Some(_) = exhausted_back.next_back() {}

        let exhausted_mixed = (0..=1).iter();
        exhausted_mixed.next();
        exhausted_mixed.next_back();

        [
            (0..=5).iter().len(),
            (0..=0).iter().len(),
            (5..=0).iter().len(),
            exhausted.len(),
            exhausted_back.len(),
            exhausted_mixed.len(),
            (0u64..=5u64).iter().len(),
            (5u64..=0u64).iter().len(),
            (5..0).iter().len(),
            (5u64..0u64).iter().len(),
        ]
    };

    assert_eq!(values, [6, 1, 0, 0, 0, 0, 6, 0, 0, 0]);

    #[cfg(target_pointer_width = "64")]
    {
        let values: Vec<u64> = rune! {
            [
                (0..=i64::MAX).iter().len(),
                (-1..=i64::MAX).iter().len(),
                (i64::MIN..i64::MAX).iter().len(),
            ]
        };

        assert_eq!(
            values,
            [(i64::MAX as u64) + 1, (i64::MAX as u64) + 2, u64::MAX]
        );
    }

    let values: Vec<(i64, i64)> = rune! {
        (0..=2).iter().enumerate().rev().collect::<Vec>()
    };
    assert_eq!(values, [(2, 2), (1, 1), (0, 0)]);

    let values: Vec<i64> = rune! {
        (0..=2).iter().take(2).rev().collect::<Vec>()
    };
    assert_eq!(values, [1, 0]);

    let values: Vec<i64> = rune! {
        (0..=2).iter().skip(1).rev().collect::<Vec>()
    };
    assert_eq!(values, [2, 1]);

    // A range whose length exceeds `usize::MAX` has no exact length.
    assert_vm_error!(
        "(0u64..=u64::MAX).iter().len()",
        Panic { reason } => {
            assert!(reason.to_string().contains("could not calculate length"), "{reason}");
        }
    );
}
