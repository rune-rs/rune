prelude!();

#[test]
fn test_const_functions_in_separate_evaluations() {
    let result: i64 = rune! {
        const fn sum(n) {
            let total = 0;
            let i = 0;

            while i < n {
                total += i;
                i += 1;
            }

            total
        }

        const FIRST = sum(5);
        const SECOND = sum(FIRST);

        const fn next(n) {
            sum(n) + SECOND
        }

        const THIRD = next(6);
        FIRST + SECOND + THIRD
    };

    assert_eq!(result, 115);
}

#[test]
fn test_const_fn_relocates_literals_and_labels() {
    let result: i64 = rune! {
        const fn alpha(tag, raw) {
            let obj = #{ count: 1, flags: 0, label: "alpha" };
            obj.count += 2;
            obj.flags |= 0b0010;
            obj.flags <<= 1;
            obj.label = "changed";

            let from_str = match tag {
                "a" => 10,
                "b" => 20,
                _ => 0,
            };

            let from_bytes = match raw {
                b"xy" => 3,
                b"zw" => 7,
                _ => 0,
            };

            let matched = match obj {
                #{ count, flags, label: "changed" } => count + flags,
                _ => 0,
            };

            let total = 0;
            for n in [1, 2, 3] {
                let temp = "scoped";
                if temp == "scoped" {
                    total += n;
                } else {
                    total += 100;
                }
            }

            from_str + from_bytes + matched + total
        }

        const fn beta(tag, raw) {
            let obj = #{ first: 1, second: 2, name: "beta" };
            obj.first += 4;
            obj.second |= 0b0100;
            obj.second <<= 1;

            let prefix = b"pq";
            let bytes_score = match raw {
                b"pq" => if prefix == b"pq" { 11 } else { 0 },
                b"rs" => 13,
                _ => 0,
            };

            let str_score = match tag {
                "x" => 2,
                "y" => 5,
                _ => 0,
            };

            let obj_score = match obj {
                #{ first, second, name: "beta" } => first + second,
                _ => 0,
            };

            let acc = 0;
            let i = 0;
            while i < 3 {
                let inner = #{ k: i };
                acc += inner.k;
                i += 1;
            }

            bytes_score + str_score + obj_score + acc
        }

        const FIRST = {
            let s = "entry-a";
            let b = b"01";
            let o = #{ z: 1 };
            if s == "entry-a" && b == b"01" && o.z == 1 {
                alpha("a", b"xy") + beta("x", b"pq")
            } else {
                0
            }
        };

        const SECOND = {
            let s = "entry-b";
            let b = b"23";
            let o = #{ w: 2 };
            if s == "entry-b" && b == b"23" && o.w == 2 {
                beta("y", b"rs") + alpha("b", b"zw")
            } else {
                0
            }
        };

        const THIRD = const { beta("x", b"pq") };

        FIRST + SECOND + THIRD + alpha("a", b"xy") + beta("y", b"rs")
    };

    assert_eq!(result, 234);
}

#[test]
fn test_const_fn_script_type_const_across_evaluations() {
    let result: i64 = rune! {
        struct Point { x, y }
        struct Pair(a, b);
        enum Tag { Empty, Num(n) }

        const ORIGIN = Point { x: 1, y: 2 };

        const fn eval_types(delta) {
            let base = ORIGIN;
            let shifted = Point { x: base.x + delta, y: base.y + delta };
            let pair = Pair(shifted.x, shifted.y);
            let tag = if delta == 0 {
                Tag::Empty
            } else {
                Tag::Num(pair.0 + pair.1)
            };

            match tag {
                Tag::Empty => 0,
                Tag::Num(n) => n,
            }
        }

        const FIRST = eval_types(3);
        const SECOND = const { eval_types(0) + eval_types(5) };
        FIRST + SECOND + eval_types(1)
    };

    assert_eq!(result, 27);
}

#[test]
fn test_const_fn_bad_arity_recursion_and_error_isolation() {
    use crate::diagnostics::{Diagnostic, FatalDiagnosticKind};

    let mut sources = crate::tests::sources(
        r#"
        const fn bad(n) {
            bad(n, 1)
        }

        const X = bad(0);
        pub fn main() { X }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build();

    assert!(result.is_err());
    assert!(diagnostics.has_error());

    let mut errors = diagnostics
        .into_diagnostics()
        .into_iter()
        .filter_map(|d| match d {
            Diagnostic::Fatal(fatal) => match fatal.into_kind() {
                FatalDiagnosticKind::CompileError(e) => Some(e),
                _ => None,
            },
            _ => None,
        });

    let err = errors.next().expect("expected fatal compile error");

    match err.kind() {
        compile::ErrorKind::Vm(vm_err) => assert!(matches!(
            vm_err.error().kind(),
            VmErrorKind::BadArgumentCount {
                expected: 1,
                actual: 2,
            }
        )),
        other => panic!("expected Vm(BadArgumentCount), got {other:?}"),
    }

    // A failing const fn in one constant must not poison later evaluations that
    // reference the same function.
    let mut sources = crate::tests::sources(
        r#"
        fn not_const() {
            1
        }

        const fn fails() {
            not_const()
        }

        const A = fails();
        const B = fails();
        pub fn main() { A + B }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build();

    assert!(result.is_err());
    let not_const_errors = diagnostics
        .into_diagnostics()
        .into_iter()
        .filter(|d| {
            matches!(
                d,
                Diagnostic::Fatal(fatal)
                    if matches!(fatal.kind(), FatalDiagnosticKind::CompileError(e) if matches!(e.kind(), compile::ErrorKind::NotConstFn { .. }))
            )
        })
        .count();
    assert_eq!(not_const_errors, 2);
}

macro_rules! test_op {
    ($ty:ty => $lhs:literal $op:tt $rhs:literal = $result:literal) => {{
        let program = format!(
            r#"const A = {lhs}; const B = {rhs}; const VALUE = A {op} B; VALUE"#,
            lhs = $lhs,
            rhs = $rhs,
            op = stringify!($op),
        );

        let out: $ty = eval(&program);

        assert_eq!(
            out, $result,
            concat!("expected ", stringify!($result), " out of program `{}`"),
            program
        );
    }};
}

#[test]
fn test_const_values() {
    let out: bool = rune!(const VALUE = true; VALUE);
    assert_eq!(out, true);

    let out: String = rune!(const VALUE = "Hello World"; VALUE);
    assert_eq!(out, "Hello World");

    let out: String = eval(
        r#"
        const VALUE = `Hello ${WORLD} ${A} ${B} ${C}`;
        const WORLD = "World";
        const A = 1;
        const B = 1.0;
        const C = true;
        VALUE
    "#,
    );
    assert_eq!(out, "Hello World 1 1.0 true");
}

#[test]
fn test_integer_ops() {
    test_op!(i64 => 1 + 2 = 3);
    test_op!(i64 => 2 - 1 = 1);
    test_op!(i64 => 8 / 2 = 4);
    test_op!(i64 => 8 * 2 = 16);
    test_op!(i64 => 0b1010 << 2 = 0b101000);
    test_op!(i64 => 0b1010 >> 2 = 0b10);
    test_op!(bool => 1 < 2 = true);
    test_op!(bool => 2 < 2 = false);
    test_op!(bool => 1 <= 1 = true);
    test_op!(bool => 2 <= 1 = false);
    test_op!(bool => 3 > 2 = true);
    test_op!(bool => 2 > 2 = false);
    test_op!(bool => 1 >= 1 = true);
    test_op!(bool => 0 >= 2 = false);
}

macro_rules! test_float_op {
    ($ty:ty => $lhs:literal $op:tt $rhs:literal = $result:literal) => {{
        let program = format!(
            r#"const A = {lhs}.0; const B = {rhs}.0; const VALUE = A {op} B; VALUE"#,
            lhs = $lhs,
            rhs = $rhs,
            op = stringify!($op),
        );

        let out: $ty = eval(&program);

        assert_eq!(
            out, $result,
            concat!("expected ", stringify!($result), " out of program `{}`"),
            program
        );
    }};
}

#[test]
fn test_float_ops() {
    test_float_op!(f64 => 1 + 2 = 3f64);
    test_float_op!(f64 => 2 - 1 = 1f64);
    test_float_op!(f64 => 8 / 2 = 4f64);
    test_float_op!(f64 => 8 * 2 = 16f64);
    test_float_op!(bool => 1 < 2 = true);
    test_float_op!(bool => 2 < 2 = false);
    test_float_op!(bool => 1 <= 1 = true);
    test_float_op!(bool => 2 <= 1 = false);
    test_float_op!(bool => 3 > 2 = true);
    test_float_op!(bool => 2 > 2 = false);
    test_float_op!(bool => 1 >= 1 = true);
    test_float_op!(bool => 0 >= 2 = false);
}

#[test]
fn test_const_collections() {
    let object: Object = rune!(fn main() { VALUE } const VALUE = #{}; main());
    assert!(object.is_empty());

    let tuple: Box<Tuple> = rune!(fn main() { VALUE } const VALUE = (); main());
    assert!(tuple.is_empty());

    let tuple: Box<Tuple> = rune!(fn main() { VALUE } const VALUE = ("Hello World",); main());
    assert_eq!(
        Some("Hello World"),
        tuple.get_value::<String>(0).unwrap().as_deref()
    );

    let vec: runtime::Vec = rune!(fn main() { VALUE } const VALUE = []; main());
    assert!(vec.is_empty());

    let vec: runtime::Vec = rune!(fn main() { VALUE } const VALUE = ["Hello World"]; main());
    assert_eq!(
        Some("Hello World"),
        vec.get_value::<String>(0).unwrap().as_deref()
    );
}

#[test]
fn test_more_complexity() {
    let result: i64 = rune! {
        const BASE = 10;
        const LIMIT = 0b1 << 10;

        const VALUE = {
            let timeout = BASE;

            while timeout < LIMIT {
                timeout *= 2;
            }

            timeout
        };

        VALUE
    };

    assert_eq!(result, 1280);
}

#[test]
fn test_if_else() {
    let result: i64 = rune! {
        const VALUE = { if true { 1 } else if true { 2 } else { 3 } };
        VALUE
    };
    assert_eq!(result, 1);

    let result: i64 = rune! {
        const VALUE = { if false { 1 } else if true { 2 } else { 3 } };
        VALUE
    };
    assert_eq!(result, 2);

    let result: i64 = rune! {
        const VALUE = { if false { 1 } else if false { 2 } else { 3 } };
        VALUE
    };
    assert_eq!(result, 3);
}

#[test]
fn test_const_fn() {
    let result: i64 = rune! {
        const VALUE = 2;
        const fn foo(n) { n + VALUE }

        fn bar() {
            const VALUE = 1;
            foo(1 + 4 / 2 - VALUE) + foo(VALUE - 1)
        }

        bar()
    };

    assert_eq!(result, 6);

    let result: String = eval(
        r#"
    const VALUE = "baz";

    const fn foo(n) {
        `foo ${n}`
    }

    foo(`bar ${VALUE}`)
    "#,
    );

    assert_eq!(result, "foo bar baz");

    let result: String = eval(
        r#"
        const VALUE = foo("bar", "baz");

        const fn foo(a, b) {
            `foo ${a} ${b} ${bar("biz")}`
        }

        const fn bar(c) {
            c
        }

        VALUE
    "#,
    );

    assert_eq!(result, "foo bar baz biz");
}

#[test]
fn test_const_fn_visibility() {
    let result: i64 = rune! {
        pub mod a {
            pub mod b {
                pub const fn out(n) {
                    n + A
                }

                const A = 1;
            }
        }

        mod b {
            pub(super) fn out() {
                crate::a::b::out(B)
            }

            const B = 2;
        }

        b::out()
    };

    assert_eq!(result, 3);
}

#[test]
fn test_const_block() {
    let result: i64 = rune! {
        let u = 2;
        let value = const { 1 << test() };
        return value - u;
        const fn test() { 32 }
    };

    assert_eq!(result, (1i64 << 32) - 2);

    let result: String = rune! {
        let var = "World";
        let prefix = const { "Hello " };
        format!("{}{}", prefix, var)
    };

    assert_eq!(result, "Hello World");

    assert_errors! {
        r#"
        let var = "World";
        return format!(const { FORMAT }, var);
        const FORMAT = "Hello {}";
        "#,
        span!(51, 67), ErrorKind::Custom { error } => {
            assert_eq!(error.to_string(), "format specification must be a string literal");
        }
    }
}

#[test]
fn test_const_patterns_in_const_eval() {
    let result: i64 = rune! {
        struct Point { x, y }
        enum Shape { Empty, Circle(r) }

        const fn answer() { 42 }
        const X = answer();
        const TUP = (1, [2, 3]);
        const OBJ = #{ a: 10, b: "ok" };
        const PT = Point { x: 4, y: 5 };
        const SH = Shape::Circle(7);

        const fn check(n, t, o, p, s) {
            let a = match n { X => 1, _ => 0 };
            let b = match t { TUP => 2, _ => 0 };
            let c = match o { OBJ => 4, _ => 0 };
            let d = match p { PT => 8, _ => 0 };
            let e = match s { SH => 16, _ => 0 };
            let miss = match #{ a: 10, b: "no" } { OBJ => 100, _ => 0 };
            let miss_len = match (1,) { TUP => 100, _ => 0 };
            let miss_empty = match Shape::Empty { SH => 100, _ => 0 };
            let miss_float = match 3.14 { X => 100, _ => 0 };
            let miss_fn = match answer { X => 100, _ => 0 };
            let miss_map = match std::collections::HashMap::new() { OBJ => 100, _ => 0 };
            a + b + c + d + e + miss + miss_len + miss_empty + miss_float + miss_fn + miss_map
        }

        const Y = check(42, (1, [2, 3]), #{ a: 10, b: "ok" }, Point { x: 4, y: 5 }, Shape::Circle(7));
        Y
    };

    assert_eq!(result, 31);

    // Unsupported pattern values (such as floats) are rejected even when the
    // outer container does not match.
    let mut sources = crate::tests::sources(
        r#"
        const PAT = (1, 3.1415);

        const fn check(value) {
            match value {
                PAT => true,
                _ => false,
            }
        }

        const OUT = check((2, 0));
        pub fn main() { OUT }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build();

    assert!(result.is_err());
    let has_unsupported = diagnostics.into_diagnostics().into_iter().any(|d| {
        matches!(
            d,
            crate::diagnostics::Diagnostic::Fatal(fatal)
                if fatal.to_string().contains("Unsupported constant value in pattern")
        )
    });
    assert!(has_unsupported);
}

#[test]
fn test_const_dag_memoized() {
    let mut source = String::from("const C0 = 1;\n");
    for i in 1..=30 {
        source.push_str(&format!("const C{i} = C{} + C{};\n", i - 1, i - 1));
    }
    source.push_str("C30");

    let value: i64 = eval(&source);
    assert_eq!(value, 1i64 << 30);
}

#[test]
fn test_const_cycle_and_conditional_const_fn() {
    assert_errors! {
        r#"
        const A = B;
        const B = A;
        A
        "#,
        span!(19, 20), ErrorKind::ConstCycle => {}
    }

    assert_errors! {
        r#"
        const A = f();
        const fn f() { A }
        A
        "#,
        span!(19, 22), ErrorKind::ConstCycle => {}
    }

    let value: i64 = rune! {
        const A = f(true);
        const fn f(b) {
            if b { 1 } else { A }
        }
        A
    };
    assert_eq!(value, 1);
}

#[test]
fn test_const_fn_called_at_runtime() {
    let value: i64 = rune! {
        const fn helper(n) { n + 1 }
        const fn compute(n) { helper(n) * 2 }

        let x = 5;
        compute(x)
    };
    assert_eq!(value, 12);
}

/// Constant functions are shared between evaluations, so they have to survive
/// an evaluation which fails.
#[test]
fn test_const_fn_after_failed_evaluation() {
    let mut diagnostics = Default::default();
    let source = "const fn f(n) { 10 / n } const A = f(0); const B = f(0); 0";
    let _ = crate::tests::compile_helper(source, &mut diagnostics).unwrap_err();

    let errors = diagnostics
        .into_diagnostics()
        .into_iter()
        .filter_map(|d| match d {
            rune::diagnostics::Diagnostic::Fatal(e) => Some(e.to_string()),
            _ => None,
        })
        .collect::<rust_alloc::vec::Vec<_>>();

    assert_eq!(errors, ["Division by zero", "Division by zero"]);
}

#[test]
fn test_const_from_value_iterative_order_and_cycle() {
    let result: (Vec<i64>, (i64, i64), Vec<String>, (bool, i64)) = rune! {
        struct Pair { first, second }
        enum Choice { NoneVal, Wrap(inner) }

        const DATA = #{
            zeta: [Some(1), None, Some(2)],
            alpha: (Pair { second: 20, first: 10 }, Choice::Wrap([3, 4])),
            middle: #{ c: 3, a: 1, b: 2 },
        };

        let opts = match DATA.zeta {
            [Some(a), None, Some(b)] => [a, b],
            _ => [],
        };

        let pair = (DATA.alpha.0.first, DATA.alpha.0.second);
        let keys = DATA.middle.keys().collect::<Vec>();
        keys.sort();
        let nested_ok = match DATA.alpha.1 {
            Choice::Wrap([3, 4]) => true,
            _ => false,
        };
        let sum = DATA.middle.a + DATA.middle.b + DATA.middle.c;
        (opts, pair, keys, (nested_ok, sum))
    };

    assert_eq!(
        result,
        (
            vec![1, 2],
            (10, 20),
            vec![String::from("a"), String::from("b"), String::from("c")],
            (true, 6),
        )
    );

    let mut sources = crate::tests::sources(
        r#"
        const CYCLE = {
            let v = [];
            v.push(v);
            v
        };
        pub fn main() { CYCLE }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build();

    assert!(result.is_err());
    let has_max_depth = diagnostics.into_diagnostics().into_iter().any(|d| {
        matches!(
            d,
            crate::diagnostics::Diagnostic::Fatal(fatal)
                if matches!(
                    fatal.kind(),
                    crate::diagnostics::FatalDiagnosticKind::CompileError(e)
                        if matches!(
                            e.kind(),
                            compile::ErrorKind::Vm(vm_err)
                                if matches!(vm_err.error().kind(), VmErrorKind::MaxConstDepth { .. })
                        )
                )
        )
    });
    assert!(has_max_depth);

    // Tall-and-wide DAG whose scheduled work exceeds Options::DEFAULT.max_const_size before
    // any leaf is popped must fail immediately with MaxConstSize.
    let mut sources = crate::tests::sources(
        r#"
        const WIDE = {
            let wide = [];
            let i = 0;
            while i < 2000 {
                wide.push(0);
                i += 1;
            }

            let cur = wide;
            let d = 0;
            while d < 40 {
                let next = [cur];
                let j = 0;
                while j < 1999 {
                    next.push(0);
                    j += 1;
                }
                cur = next;
                d += 1;
            }
            cur
        };
        pub fn main() { WIDE }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build();

    assert!(result.is_err());
    let has_max_size = diagnostics.into_diagnostics().into_iter().any(|d| {
        matches!(
            d,
            crate::diagnostics::Diagnostic::Fatal(fatal)
                if matches!(
                    fatal.kind(),
                    crate::diagnostics::FatalDiagnosticKind::CompileError(e)
                        if matches!(
                            e.kind(),
                            compile::ErrorKind::Vm(vm_err)
                                if matches!(vm_err.error().kind(), VmErrorKind::MaxConstSize { .. })
                        )
                )
        )
    });
    assert!(has_max_size);
}

#[test]
fn test_const_value_is_not_aliased_across_mutations() {
    let result: (Vec<i64>, i64, String, i64) = rune! {
        struct Boxed { value }

        const V = [1, 2];
        const O = #{ n: 1 };
        const S = "hi";
        const B = Boxed { value: 10 };

        const fn mutate_all() {
            let v = V;
            v.push(3);
            let o = O;
            o.n = 99;
            let s = S;
            s.push_str("!");
            let b = B;
            b.value = 42;
            v.len() + o.n + s.len() + b.value
        }

        const MUTATED = mutate_all();
        const OBSERVED = (V, O.n, S, B.value);
        OBSERVED
    };

    assert_eq!(result, (vec![1, 2], 1, String::from("hi"), 10));
}

#[test]
fn test_const_early_return_and_unit_cached() {
    let result: i64 = rune! {
        const A = {
            if true {
                return 42;
            }
            0
        };
        const BLOCK = const {
            if true {
                return 5;
            }
            0
        };
        const U = {
            let x = 1;
        };
        const B = A + A + BLOCK + BLOCK;
        const C = {
            U;
            U;
            7
        };
        B + C
    };

    assert_eq!(result, 101);
}

#[test]
fn test_const_direct_self_cycle() {
    assert_errors! {
        r#"
        const A = A;
        A
        "#,
        span!(19, 20), ErrorKind::ConstCycle => {}
    }
}

#[test]
fn test_failed_const_resets_evaluating_state() {
    let mut diagnostics = Default::default();
    let source = r#"
        const A = 10 / 0;
        const B = A + 1;
        pub fn main() { B }
    "#;
    let _ = crate::tests::compile_helper(source, &mut diagnostics).unwrap_err();

    let errors = diagnostics
        .into_diagnostics()
        .into_iter()
        .filter_map(|d| match d {
            rune::diagnostics::Diagnostic::Fatal(e) => Some(e.to_string()),
            _ => None,
        })
        .collect::<rust_alloc::vec::Vec<_>>();

    assert_eq!(errors, ["Division by zero", "Division by zero"]);
}

#[test]
fn test_with_const_unit_debug_info() {
    let source_text = r#"
        const fn helper(n) { n + 1 }
        const X = helper(41);
        static S = X;
        pub fn main() { S }
    "#;

    let mut sources = crate::tests::sources(source_text);
    let mut const_unit = None;
    let mut diagnostics = Diagnostics::new();
    let _unit = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .with_const_unit(&mut const_unit)
        .build()
        .expect("should compile");

    let const_unit = const_unit.expect("expected const unit");
    let debug = const_unit.debug_info().expect("expected debug info");
    assert!(!debug.functions.is_empty());
    assert!(!debug.instructions.is_empty());
    assert!(debug
        .instructions
        .values()
        .all(|inst| inst.span.end.into_usize() <= source_text.len()));

    #[cfg(feature = "emit")]
    {
        let mut out = crate::termcolor::Buffer::no_color();
        const_unit
            .emit_instructions(&mut out, &sources, true)
            .expect("emit instructions should succeed");
        let text = String::from_utf8(out.into_inner()).expect("utf8");
        assert!(text.contains("fn helper(n)"), "{text}");
        assert!(text.contains("fn X"), "{text}");
        assert!(text.contains("fn S"), "{text}");
    }

    // With debug_info disabled, the const unit is still captured without debug info.
    let mut sources = crate::tests::sources(source_text);
    let mut options = Options::default();
    options.debug_info(false);
    let mut const_unit = None;
    let _unit = prepare(&mut sources)
        .with_options(&options)
        .with_const_unit(&mut const_unit)
        .build()
        .expect("should compile");
    let const_unit = const_unit.expect("expected const unit");
    assert!(const_unit.debug_info().is_none());

    // A script with no constants leaves the output slot empty.
    let mut sources = crate::tests::sources("pub fn main() { 1 }");
    let mut const_unit = None;
    let _unit = prepare(&mut sources)
        .with_const_unit(&mut const_unit)
        .build()
        .expect("should compile");
    assert!(const_unit.is_none());

    // A failing constant evaluation still returns the compiled const unit.
    let mut sources = crate::tests::sources("const A = 1 / 0; pub fn main() { A }");
    let mut const_unit = None;
    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .with_const_unit(&mut const_unit)
        .build();
    assert!(result.is_err());
    let const_unit = const_unit.expect("expected const unit on eval error");
    assert!(const_unit.debug_info().is_some());
}

#[test]
fn test_const_eval_isolates_runtime_context() {
    use crate::diagnostics::{Diagnostic, FatalDiagnosticKind};
    use std::sync::atomic::{AtomicBool, Ordering};

    let called = Arc::try_new(AtomicBool::new(false)).unwrap();
    let called_in_fn = called.clone();

    let mut host = crate::Module::with_crate("host").unwrap();
    host.function("side_effect", move || {
        called_in_fn.store(true, Ordering::SeqCst);
        42i64
    })
    .build()
    .unwrap();

    let mut context = Context::with_default_modules().unwrap();
    context.install(host).unwrap();

    // Custom host function registered on the compilation context must not be
    // callable during constant evaluation.
    let mut sources = crate::tests::sources(
        r#"
        const A = host::side_effect();
        pub fn main() { A }
        "#,
    );
    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut diagnostics)
        .build();
    assert!(result.is_err());
    assert!(!called.load(Ordering::SeqCst));
    assert!(diagnostics.into_diagnostics().into_iter().any(|d| {
        matches!(
            d,
            Diagnostic::Fatal(fatal)
                if matches!(fatal.kind(), FatalDiagnosticKind::CompileError(e) if matches!(e.kind(), compile::ErrorKind::NotConstFn { .. }))
        )
    }));

    // I/O functions such as std::io::println must not be callable during
    // constant evaluation even when stdio is enabled in the compilation context.
    let mut sources = crate::tests::sources(
        r#"
        const A = std::io::println("hi");
        pub fn main() { A }
        "#,
    );
    let mut diagnostics = Diagnostics::new();
    let result = prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut diagnostics)
        .build();
    assert!(result.is_err());
    assert!(diagnostics.into_diagnostics().into_iter().any(|d| {
        matches!(
            d,
            Diagnostic::Fatal(fatal)
                if matches!(fatal.kind(), FatalDiagnosticKind::CompileError(e) if matches!(e.kind(), compile::ErrorKind::NotConstFn { .. }))
        )
    }));

    // The host function still works normally at runtime using the same context.
    let mut sources = crate::tests::sources(
        r#"
        pub fn main() { host::side_effect() }
        "#,
    );
    let mut diagnostics = Diagnostics::new();
    let unit = prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut diagnostics)
        .build()
        .expect("runtime call to host function should compile");
    let mut vm = Vm::new(
        Arc::try_new(context.runtime().unwrap()).unwrap(),
        Arc::try_new(unit).unwrap(),
    );
    let output: i64 = crate::from_value(vm.call(["main"], ()).unwrap()).unwrap();
    assert_eq!(output, 42);
    assert!(called.load(Ordering::SeqCst));
}

#[test]
fn test_unused_const_and_const_fn_diagnostics() {
    use crate::diagnostics::{Diagnostic, WarningDiagnosticKind};

    let mut sources = crate::tests::sources(
        r#"
        const UNUSED_C = 1;
        const fn unused_f() { 2 }
        const fn used_by_const() { 3 }
        const USED_C = used_by_const();
        pub fn main() { USED_C }
        "#,
    );

    let mut diagnostics = Diagnostics::new();
    let unit = prepare(&mut sources)
        .with_diagnostics(&mut diagnostics)
        .build()
        .expect("should compile");
    let _ = unit;

    let not_used = diagnostics
        .into_diagnostics()
        .into_iter()
        .filter(|d| {
            matches!(
                d,
                Diagnostic::Warning(w) if matches!(w.kind(), WarningDiagnosticKind::NotUsed { .. })
            )
        })
        .count();

    assert_eq!(not_used, 2);
}

/// A constant function called from a loop inside another constant is assembled
/// once and called repeatedly.
#[test]
fn test_const_fn_in_loop() {
    let result: i64 = rune! {
        const fn double(n) { n * 2 }

        const VALUE = {
            let n = 1;
            let i = 0;

            while i < 10 {
                n = double(n);
                i += 1;
            }

            n
        };

        VALUE
    };

    assert_eq!(result, 1024);
}

/// A constant function runs in a virtual machine, so it can construct and match
/// user defined types while it computes its value, even though those types
/// cannot be constant values themselves.
#[test]
fn test_const_fn_uses_user_types() {
    let result: i64 = rune! {
        enum Op { Add, Mul(a, b) }
        struct Point { x, y }

        const fn evaluate() {
            let op = Op::Mul(6, 7);
            let p = Point { x: 1, y: 2 };

            let n = match op {
                Op::Add => 0,
                Op::Mul(a, b) => a * b,
            };

            n + p.x + p.y
        }

        const VALUE = evaluate();
        VALUE
    };

    assert_eq!(result, 45);
}

/// A constant function is assembled once and called in a virtual machine, so it
/// can call itself. The recursion costs virtual machine call frames rather than
/// compiler stack frames.
#[test]
fn test_const_fn_recursion() {
    let result: i64 = rune! {
        const fn fib(n) {
            if n < 2 {
                n
            } else {
                fib(n - 1) + fib(n - 2)
            }
        }

        const VALUE = fib(15);
        VALUE
    };

    assert_eq!(result, 610);
}

/// Two constant functions which call each other are both assembled before
/// either is called, so their mutual recursion resolves.
#[test]
fn test_const_fn_mutual_recursion() {
    let result: bool = rune! {
        const fn is_even(n) {
            if n == 0 {
                true
            } else {
                is_odd(n - 1)
            }
        }

        const fn is_odd(n) {
            if n == 0 {
                false
            } else {
                is_even(n - 1)
            }
        }

        const VALUE = is_even(10);
        VALUE
    };

    assert_eq!(result, true);
}
