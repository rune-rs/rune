#![allow(clippy::unit_cmp)]

prelude!();

#[test]
fn test_template_string() {
    let out: String = eval(
        r#"
        let name = "John Doe";
        `Hello ${name}, I am ${1 - 10} years old!`
        "#,
    );
    assert_eq!(out, "Hello John Doe, I am -9 years old!");

    // Contrived expression with an arbitrary sub-expression.
    // This tests that the temporary variables used during calculations do not
    // accidentally clobber the scope.
    let out: String = eval(
        r#"
        let name = "John Doe";

        `Hello ${name}, I am ${{
            let a = 20;
            a += 2;
            a
        }} years old!`
        "#,
    );
    assert_eq!(out, "Hello John Doe, I am 22 years old!");
}

#[test]
fn test_complex_field_access() {
    let out: Option<i64> = eval(
        r#"
        fn foo() {
            #{hello: #{world: 42}}
        }

        Some((foo()).hello["world"])
    "#,
    );
    assert_eq!(out, Some(42));
}

#[test]
fn test_for_range_mutation_and_bounds() {
    let out: i64 = eval(
        r#"
        let s = 0;
        let e = 5;
        let sum = 0;

        for i in s..e {
            s = 100;
            e = 0;
            sum += i;
        }

        sum
        "#,
    );
    assert_eq!(out, 10);

    let out: i64 = eval(
        r#"
        let sum = 0;

        for i in 0..10 {
            if i == 2 {
                continue;
            }
            if i == 6 {
                break;
            }
            sum += i;
        }

        sum
        "#,
    );
    assert_eq!(out, 13);

    let out: i64 = eval(
        r#"
        let sum = 0;

        for i in 0i64..5u64 {
            sum += i;
        }

        sum
        "#,
    );
    assert_eq!(out, 10);

    let out: Vec<char> = eval(
        r#"
        let out = [];
        for c in 'a'..'e' {
            out.push(c);
        }
        out
        "#,
    );
    assert_eq!(out, ['a', 'b', 'c', 'd']);

    let out: Vec<char> = eval(
        r#"
        let out = [];
        for c in '\u{D7FE}'..'\u{E002}' {
            out.push(c);
        }
        out
        "#,
    );
    assert_eq!(out, ['\u{D7FE}', '\u{D7FF}', '\u{E000}', '\u{E001}']);
}

#[test]
fn test_for_float_range_errors() -> Result<()> {
    let context = Context::with_default_modules()?;
    let mut sources = Sources::new();
    sources.insert(Source::new(
        "test",
        r#"
        pub fn main() {
            for _ in 1.0..0.0 {}
        }
        "#,
    )?)?;
    let unit = prepare(&mut sources).with_context(&context).build()?;
    let mut vm = Vm::new(Arc::try_new(context.runtime()?)?, Arc::try_new(unit)?);
    assert!(vm.call(["main"], ()).is_err());
    Ok(())
}
