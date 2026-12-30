//! Which names the parts of a `select` see.
//!
//! The names bound by the pattern of a branch belong to the body of that
//! branch. Its future is evaluated before there is anything to bind, and
//! neither the other branches nor the code after the `select` see them.

prelude!();

/// The future used to resolve the name to the binding it was about to produce,
/// which failed to compile.
#[test]
fn a_future_sees_the_variable_its_pattern_shadows() {
    let out: i64 = rune! {
        async fn f(v) { v + 1 }

        let value = 1;
        select { value = f(value) => value * 10, }
    };

    assert_eq!(out, 20);
}

/// Every name in a pattern is affected, not only a pattern which is one.
#[test]
fn a_future_sees_the_variables_a_nested_pattern_shadows() {
    let out: i64 = rune! {
        async fn f(a, b) { (b, a) }

        let a = 1;
        let b = 2;
        select { (a, b) = f(a, b) => a * 10 + b, }
    };

    assert_eq!(out, 21);
}

/// An async block captures the variable rather than naming it directly, which
/// resolves through the same scopes.
#[test]
fn a_future_captures_the_variable_its_pattern_shadows() {
    let out: i64 = rune! {
        let value = 1;
        select { value = async { value + 1 } => value * 10, }
    };

    assert_eq!(out, 20);
}

/// A branch which shadows a name does not change what the name means in the
/// future of another branch, whichever of them comes first.
#[test]
fn a_pattern_is_not_seen_by_the_future_of_another_branch() {
    let out: i64 = rune! {
        async fn f(v) { v + 1 }

        let value = 1;

        let a = select {
            value = f(value) => value,
            other = f(value) => other,
        };

        let b = select {
            other = f(value) => other,
            value = f(value) => value,
        };

        a * 10 + b
    };

    assert_eq!(out, 22);
}

/// The name goes back to meaning the outer variable once the `select` is over.
#[test]
fn a_shadowed_variable_keeps_its_value() {
    let out: i64 = rune! {
        async fn f(v) { v + 1 }

        let value = 1;
        let inner = select { value = f(value) => value, };
        inner * 10 + value
    };

    assert_eq!(out, 21);
}

/// A `default` branch used to leave its scope behind. The variables around the
/// `select` have to be usable after it regardless.
#[test]
fn outer_variables_are_usable_after_a_default() {
    let out: i64 = rune! {
        let a = 1;
        let b = select { default => a + 1, };
        let c = 3;
        a * 100 + b * 10 + c
    };

    assert_eq!(out, 123);
}

/// With the scope left behind, the end of a block closed that scope instead of
/// the one of the block, and the name after it meant the variable inside.
#[test]
fn a_block_with_a_default_ends_its_own_variables() {
    let out: i64 = rune! {
        let value = 1;

        let inner = {
            let value = 2;
            select { default => 0, };
            value
        };

        inner * 10 + value
    };

    assert_eq!(out, 21);
}

/// What an async block or a closure captures is recorded in its scope, so
/// closing the one left behind by a `default` lost every capture.
#[test]
fn captures_survive_a_default() {
    let out: i64 = rune! {
        let value = 1;
        let block = async { select { default => value + 1, } };
        let closure = async || { select { default => value + 2, } };
        block.await * 10 + closure().await
    };

    assert_eq!(out, 23);
}

#[test]
fn select_multiple_branches_and_completion() {
    let out: (i64, i64) = rune! {
        async fn foo(n) { n }

        let count = 0;
        let sum = 0;

        let a = foo(42);
        let b = foo(43);

        for _ in 0..4 {
            let value = select {
                value = a => value,
                value = b => value,
            };

            if let () = value {
                break;
            }

            count += 1;
            sum += value;
        }

        (count, sum)
    };

    assert_eq!(out, (2, 85));
}

#[test]
fn select_multiple_branches_with_default() {
    let out: (i64, i64) = rune! {
        async fn foo(n) { n }

        let count = 0;
        let sum = 0;

        let a = foo(42);
        let b = foo(43);

        for _ in 0..4 {
            let value = select {
                value = a => value,
                value = b => value,
                default => 10,
            };

            if let () = value {
                break;
            }

            count += 1;
            sum += value;
        }

        (count, sum)
    };

    assert_eq!(out, (4, 105));
}
