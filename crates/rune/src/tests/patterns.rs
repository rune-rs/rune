prelude!();

use ErrorKind::*;
use VmErrorKind::*;

#[test]
fn test_bad_pattern() {
    // Attempting to assign to an unmatched pattern leads to a panic.
    assert_vm_error!(
        "let [] = [1, 2, 3];",
        Panic { reason } => {
            assert_eq!(reason.to_string(), "pattern did not match");
        }
    );
}

#[test]
fn test_const_in_pattern() {
    macro_rules! test_case_s {
        ($pat1:expr, $pat2:expr) => {
            let string = format!(
                r#"
                const PAT1 = {pat1};
                const PAT2 = {pat2};
                const PAT3 = {{
                    if true {{
                        {pat2}
                    }} else {{
                        {pat1}
                    }}
                }};

                let value = {pat1};
                let a = match value {{ PAT => 1, _ => 5 }};
                let b = match value {{ PAT2 => 2, _ => 6 }};
                let c = match value {{ PAT3 => 3, _ => 7 }};
                let d = match value {{ PAT4 => 4, _ => 8 }};
                (a, b, c, d)
                "#,
                pat1 = $pat1,
                pat2 = $pat2,
            );

            let tuple: (i64, i64, i64, i64) = eval(string);
            assert_eq!(tuple, (1, 6, 7, 4));
        };
    }

    macro_rules! test_case {
        ($pat1:expr, $pat2:expr) => {
            test_case_s!(stringify!($pat1), stringify!($pat2))
        };
    }

    test_case!(true, false);
    test_case!('a', 'b');
    test_case!(b'a', b'b');
    test_case!(10, 20);
    test_case!("abc", "def");
    test_case!(b"abc", b"def");
    test_case!((1, 2), (3, 4));
    test_case!([1, 2], [3, 4]);
    test_case!([1, (3, 4)], [3, (3, 4)]);
    test_case_s!("#{foo: 12}", "#{bar: 12}");
    test_case_s!("#{}", "#{bar: 12}");

    assert_errors! {
        r#"
        const PAT = 3.1415;

        pub fn main() {
            let value = 3.1415;
            match value { PAT => true, _ => false }
        }
        "#,
        span!(112, 115), Custom { error } => {
            assert_eq!(error.to_string(), "Unsupported constant value in pattern");
        }
    }
}

#[test]
fn test_or_pattern() {
    // An or-pattern matches when the value equals any of its alternatives, and
    // falls through to the next arm when it equals none of them.
    let out: (i64, i64, i64, i64) = eval(
        r#"
        fn classify(n) {
            match n {
                1 | 2 | 3 => 1,
                _ => 0,
            }
        }
        (classify(1), classify(2), classify(3), classify(4))
        "#,
    );
    assert_eq!(out, (1, 1, 1, 0));
}

#[test]
fn test_or_pattern_strings() {
    let out: (i64, i64) = eval(
        r#"
        fn f(s) { match s { "a" | "b" => 1, _ => 0 } }
        (f("b"), f("z"))
        "#,
    );
    assert_eq!(out, (1, 0));
}

#[test]
fn test_or_pattern_with_guard() {
    let out: (i64, i64) = eval(
        r#"
        fn f(n) {
            match n {
                1 | 2 if n > 1 => 2,
                1 | 2 => 1,
                _ => 0,
            }
        }
        (f(1), f(2))
        "#,
    );
    assert_eq!(out, (1, 2));
}

#[test]
fn test_or_pattern_multiple_arms() {
    let out: i64 = eval(
        r#"
        match 7 {
            1 | 2 => 10,
            6 | 7 | 8 => 20,
            _ => 30,
        }
        "#,
    );
    assert_eq!(out, 20);
}

#[test]
fn test_or_pattern_binding_rejected() {
    // Every alternative binds no variables, since there would be no single
    // value for the arm body to read a binding back from.
    assert_errors! {
        "pub fn main() { match 1 { a | b => 1, _ => 0 } }",
        _, OrPatternBinding
    };

    assert_errors! {
        "pub fn main() { match 1 { 1 | x => 1, _ => 0 } }",
        _, OrPatternBinding
    };
}

#[test]
fn test_at_pattern() {
    let out: (i64, i64) = eval(
        r#"
        let n @ 1 = 1;
        let t @ (a, b) = (3, 4);
        let (x, y) = t;
        (n + a, b + x + y)
        "#,
    );
    assert_eq!(out, (4, 11));

    let out: i64 = eval(
        r#"
        fn f(v) {
            match v {
                n @ 1 => n + 100,
                v @ [a, b] => v.len() + a + b,
                o @ #{x} => o.x + x,
                _ => 0,
            }
        }
        f(1) + f([5, 6]) + f(#{x: 10})
        "#,
    );
    assert_eq!(out, 101 + 13 + 20);
}

#[test]
fn test_at_pattern_nested_refutable() {
    let out: i64 = eval(
        r#"
        match (1, 2) {
            (a, b @ 3) => 1,
            (a, b @ 2) => a + b,
            _ => 0,
        }
        "#,
    );
    assert_eq!(out, 3);
}

#[test]
fn test_let_else() {
    let out: i64 = eval(
        r#"
        fn f(v) {
            let Some(x) = v else { return -1 };
            x + 1
        }
        f(Some(41)) + f(None)
        "#,
    );
    assert_eq!(out, 41);

    let out: i64 = eval(
        r#"
        let total = 0;
        for v in [Some(1), None, Some(5)] {
            let Some(n) = v else { continue };
            total += n;
        }
        let (a, 2) = (1, 2) else { panic!("no") };
        total + a
        "#,
    );
    assert_eq!(out, 7);
}

#[test]
fn test_let_else_must_not_fall_through() {
    // An else block which doesn't diverge panics rather than continuing with
    // unbound variables.
    assert_vm_error!(
        "let Some(x) = None else { 0 }; x",
        Panic { reason } => {
            assert_eq!(reason.to_string(), "pattern did not match");
        }
    );
}

#[test]
fn test_rest_pattern_in_the_middle() {
    let out: Vec<i64> = eval(
        r#"
        fn f(v) {
            match v {
                [1, .., 6] => 1,
                [2, a, .., b, 6] => a * 10 + b,
                [.., 7] => 3,
                _ => 0,
            }
        }
        [
            f([1, 2, 3, 4, 5, 6]),
            f([2, 3, 0, 5, 6]),
            f([7]),
            f([1, 6, 8]),
            f([1]),
        ]
        "#,
    );
    assert_eq!(out, [1, 35, 3, 0, 0]);

    // The rest pattern may stand for no items at all, but an item can't be
    // matched from both ends.
    let out: (bool, bool) = eval(
        r#"
        fn f(v) { match v { [1, .., 1] => true, _ => false } }
        (f([1, 1]), f([1]))
        "#,
    );
    assert_eq!(out, (true, false));
}

#[test]
fn test_rest_pattern_in_the_middle_of_a_tuple() {
    let out: (i64, i64) = eval(
        r#"
        let (first, .., last) = (1, "a", "b", 4);
        let (.., [a, .., b]) = (0, [5, 6, 7]);
        (first + last, a + b)
        "#,
    );
    assert_eq!(out, (5, 12));
}

#[test]
fn test_rest_pattern_in_the_middle_of_a_struct() {
    let out: (i64, i64, i64, i64) = eval(
        r#"
        struct Point(x, y, z);
        enum Shape { Line(a, b, c, d) }

        let Point(x, .., z) = Point(1, 2, 3);
        let Shape::Line(a, .., c, d) = Shape::Line(4, 5, 6, 7);
        let Point(.., last) = Point(1, 2, 8);
        let Point(p, .., q, r) = Point(1, 2, 3);
        (x + z, a + c + d, last, p + q + r)
        "#,
    );
    assert_eq!(out, (4, 17, 8, 6));
}

#[test]
fn test_multiple_rest_patterns_rejected() {
    assert_errors! {
        "pub fn main() { match [1, 2] { [.., 1, ..] => 1, _ => 0 } }",
        _, MultipleRestPatterns
    };

    assert_errors! {
        "pub fn main() { match (1, 2) { (.., ..) => 1, _ => 0 } }",
        _, MultipleRestPatterns
    };
}
