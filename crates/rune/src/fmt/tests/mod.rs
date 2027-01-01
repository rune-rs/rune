#![cfg(not(miri))]

#[macro_use]
mod macros;

#[test]
fn format_literals() {
    assert_format!(
        r#"
        -100;
        100;
        100.0;
        -100.0;
        100.0e10;
        -100.0e10;
        true;
        false;
        "hello world";
        b"hello world";
        "#
    )
}

#[test]
fn test_layout_string() {
    assert_format!(
        r#"
        let x = 1; let y = 2; x + y
        "#,
        r#"
        let x = 1;
        let y = 2;

        x + y
        "#
    );
}

#[test]
fn fmt_comment_line() {
    assert_format!(
        r#"
        pub fn main() {
            // test 1
            if true {
                // test 2.1
                let a = 1;
                // test 2.2
            }
            // test 3
        }
        "#
    );
}

#[test]
fn avoid_block_inject() {
    assert_format!(
        r#"
        pub fn main() {
            if true {
                let a = 1;
            }
        }
        "#
    );
}

/// https://github.com/rune-rs/rune/issues/684
#[test]
fn bug_684() {
    assert_format!(
        r#"
        pub fn main() {
            /*
            test
            */
        }
        "#
    );

    assert_format!(
        r#"
        pub fn main() {/*
            test
            */}
        "#,
        r#"
        pub fn main() { /*
            test
            */
        }
        "#,
    );
}

#[test]
fn keep_trailing_comments() {
    assert_format!(
        r#"
        pub fn main() {
            let var = 42; // THIS is really important.
        }
        "#
    );

    assert_format!(
        r#"
        const DOVECOT_UNCHANGED = [
            //("dovecot-core", "dovecot-db.conf.ext"),
            ("dovecot-core", "dovecot-dict-auth.conf.ext"),
            ("dovecot-core", "dovecot-dict-sql.conf.ext"),
            ("dovecot-core", "dovecot-sql.conf.ext"),
            //("dovecot-core", "dovecot.conf"),
        ];
        "#
    );
}

#[test]
fn comment_after_moved_line_comment() {
    assert_format!(
        r#"
        pub fn main() {
            let x = 1 + // one
                2 /* two
                   more */;
        }
        "#,
        r#"
        pub fn main() {
            let x = 1 + 2; // one
            /* two
                   more */
        }
        "#
    );
}

#[test]
fn fmt_block_comment_indent2() {
    assert_format!(
        r#"
        /* HI BOB */

        let a = 42;

        // HI BOB

        let a = 42;

        // HI BOB
        let a = 42;

        /* HI BOB */
        let a = 42;
        "#
    );

    assert_format!(
        r#"
        /* HI BOB */

        pub fn test() {
            /* test1
            test2 */

            if true {
                /*
                if false {
                    // test3
                }
                */
            }

            /* else {
                // test 4
            } */
        }
        /* test 5.1
            test 5.2
                test 5.3
        */
        "#
    );
}

/// https://github.com/rune-rs/rune/issues/703
#[test]
fn bug_703() {
    const EXPECTED: &str = r#"
    pub fn main() {
        const TEST = 1;
    }
    "#;

    assert_format!(EXPECTED, EXPECTED);
}

#[test]
fn fmt_global_static() {
    const INPUT: &str = r#"
    static TEST1 = 1;static TEST2;
    pub static TEST3 = [1, 2];
    "#;

    const EXPECTED: &str = r#"
    static TEST1 = 1;
    static TEST2;
    pub static TEST3 = [1, 2];
    "#;

    assert_format!(INPUT, EXPECTED)
}

#[test]
fn fmt_global_const() {
    const INPUT: &str = r#"
    const TEST1 = 1;const TEST2 = 2;
    const TEST3 = 1;
    "#;

    const EXPECTED: &str = r#"
    const TEST1 = 1;
    const TEST2 = 2;
    const TEST3 = 1;
    "#;

    assert_format!(INPUT, EXPECTED)
}

/// This tests that we have "reasonable defaults" when we have something to
/// format which contains no existing line hints.
#[test]
fn format_compact() {
    assert_format!(
        r#"
        pub fn main(){let value=0;while value<100{if value>=50{break;}value=value+1;}println!("The value is {}",value); // => The value is 50
        }
        "#,
        r#"
        pub fn main() {
            let value = 0;

            while value < 100 {
                if value >= 50 {
                    break;
                }

                value = value + 1;
            }

            println!("The value is {}", value); // => The value is 50
        }
        "#
    );
}

#[test]
fn format_items() {
    assert_format!(
        r#"
        struct    Foo
        struct    Foo    ;;;
        "#,
        r#"
        struct Foo;
        struct Foo;
        "#
    );

    assert_format!(
        r#"
        let a=10;
        let b/*stuck in the middle with you*/=10;
        let c=10;

        struct     Foo { foo,,, }
        struct     Foo  (foo,,,)
        struct    Foo
        struct    Foo    ;;;
        enum Foo {Bar}
        enum Foo

        /// Hello!   
        fn hello(foo, bar,   baz,,,    ) {
            fn bar() {
            let                  a = 42;
            // Hello world
            // WHAT
            // BYE
            }
        }

        // HI BOB
        "#,
        r#"
        let a = 10;
        let b /*stuck in the middle with you*/ = 10;
        let c = 10;

        struct Foo {
            foo,
        }
        struct Foo(foo);
        struct Foo;
        struct Foo;
        enum Foo {
            Bar,
        }
        enum Foo {}

        /// Hello!
        fn hello(foo, bar, baz) {
            fn bar() {
                let a = 42;
                // Hello world
                // WHAT
                // BYE
            }
        }

        // HI BOB
        "#
    );
}

#[test]
fn items() {
    assert_format!("const ITEM = 42;", "const ITEM = 42;");

    assert_format!(
        r#"
        enum Foo {
            Bar,
            Baz(tuple),
            Struct {
                a,
                b,
            },
        }
        "#
    );

    assert_format!(
        r#"
        struct Bar;

        struct Foo(tuple);

        struct Foo {
            field,
        }
        "#
    );
}

#[test]
fn patterns() {
    assert_format!("let (a,,,) = (a,,,,);", "let (a,) = (a,);");
    assert_format!("let () = ()", "let () = ();");
    assert_format!("let ::a::b::c = #{ foo: 42 };");
    assert_format!(
        "let ::   a::b   ::c = ::   a::b   ::c",
        "let ::a::b::c = ::a::b::c;"
    );
    assert_format!(
        "let ::a   ::b::<::b, ::c    ::d>::c = 42;",
        "let ::a::b::<::b, ::c::d>::c = 42;"
    );
    assert_format!(
        "for _ in 121/10..=1*2-100{}",
        r#"
        for _ in 121 / 10..=1 * 2 - 100 {
        }
        "#
    );
    assert_format!("let _ = |(a,,d,),,,a| 42;", "let _ = |(a, d), a| 42;");
    assert_format!("let _ = |    |    42    ;", "let _ = || 42;");
    assert_format!("let _ = ||    42    ;", "let _ = || 42;");
    assert_format!("let #[ignore] (a,) = (42,);");
    assert_format!(
        r#"
        let #{ a, b, c: d } = value;
        let #{} = value;
        let #{ a } = value;
        let #{ a: b } = value;
        let Foo { a } = value;
        let Foo {} = value;
        let Foo { a: b } = value;
        let Foo { a: b, .. } = value;
        let Foo { a: _, .. } = value;
        "#
    );
}

#[test]
fn expressions() {
    assert_format!("let a = #{};");
    assert_format!(
        "let a = Foo{foo,bar,,baz:42};",
        "let a = Foo { foo, bar, baz: 42 };"
    );
    assert_format!("let a = #{ foo: 42, bar };");
    assert_format!(
        "let a = #{   foo: 42    ,,,,  bar};",
        "let a = #{ foo: 42, bar };"
    );
    assert_format!("let a=(42*20)+52/2;", "let a = (42 * 20) + 52 / 2;");

    assert_format!(
        "if let var = 10 {20} else if true {5*1} else {20+30}",
        r#"
        if let var = 10 {
            20
        } else if true {
            5 * 1
        } else {
            20 + 30
        }
        "#
    );

    assert_format!(
        "while let var = 10{1+2}",
        r#"
        while let var = 10 {
            1 + 2
        }
        "#
    );

    assert_format!(
        "loop{1+2}",
        r#"
        loop {
            1 + 2
        }
        "#
    );

    assert_format!(
        "for(a,b)in iter {v = a + b}",
        r#"
        for (a, b) in iter {
            v = a + b
        }
        "#
    );

    assert_format!(
        "match foo {(1, 2)=>{true},true=>false,}",
        r#"
        match foo {
            (1, 2) => {
                true
            }
            true => false,
        }"#
    );

    assert_format!("value .   field    [   42]", "value.field[42]");

    assert_format!(
        "value   .   field   (1, 2, 3      ,,,,4)",
        "value.field(1, 2, 3, 4)"
    );

    assert_format!(
        "value   .   field   (1, 2, 3      ,,,,4)    .   await   ?",
        "value.field(1, 2, 3, 4).await?"
    );

    assert_format!(
        r#"
        value   .   field   (1, 2, 3      ,,,,4);;;
        let var = 42
        "#,
        r#"
        value.field(1, 2, 3, 4);
        let var = 42;
        "#
    );

    assert_format!(
        r#"
        #[test] a.b.c(42)
        "#
    );

    assert_format!(
        r#"
        #[test] a.b.c(#[cfg(ignore)] 42)
        "#
    );

    assert_format!(
        "1..2 1.. .. ..1 1..=2 ..=1",
        r#"
        1..2
        1..
        ..
        ..1
        1..=2
        ..=1
        "#
    );

    assert_format!(
        r#"
        1 * 2..1 * 2
        1 * 2..
        ..
        ..1 * 2
        1 * 4..=2
        ..=1 * 2
        "#
    );

    assert_format!(
        r#"
        -foo
        *foo
        &foo
        !foo
        "#,
        r#"
        -foo * foo & foo
        !foo
        "#
    );

    assert_format!(
        r#"
        let c = |a| |b| |c| a + b + c;

        (dx * dx + dy * dy + dz * dz).sqrt();
        bj.vx = bj.vx + (dx * bm);
        "#
    );

    assert_format!(
        r#"
        let _ = #{ a, b, c: d };
        let _ = #{};
        let _ = #{ a };
        let _ = #{ a: b };
        let _ = Foo { a };
        let _ = Foo {};
        let _ = Foo { a: b };
        "#
    );

    assert_format!(
        r#"
        'label: 'label: 'label: 42
        'label: 'label: 'label: {
            1 + 2
        }
        "#
    );

    assert_format!(
        r#"
        return;
        return 10;
        break 'label;
        break 'label 10;
        break 'label 'label 20;
        continue;
        continue 'label;
        continue 'label 'label;
        yield;
        yield 10;
        "#
    );

    assert_format!(
        r#"
        let value = match value {
            Some(value) => value,
            Some(value) => value,
        };
        "#
    );

    assert_format!(
        r#"
        let value = select {
            Some(value) = a.next() => value,
            Some(value) = b.next() => value,
            default => value,
        };

        let value = select {
            Some(value) => value,
            Some(value) = b.next() => value,
            default => value,
        };
        "#
    );

    assert_format!(
        r#"
        mod test {
            fn foo() {
                42
            }
        }

        mod bar;
        "#
    );

    assert_format!(
        r#"
        while path < 10 {
        }
        "#
    );

    assert_format!(
        r#"
        [
            // hello
            #{ a: 42 },
        ]
        "#
    );

    assert_format!(r#"`http://httpstat.us/200?sleep=${timeout}`"#);

    assert_format!(
        r#"
        let _ = async {};
        let _ = async || {};
        let _ = async |a| {};
        let _ = async |a, b| {};
        let _ = async {
            a + b
        };
        "#
    );

    assert_format!(
        r#"
        if values - current_joltage < 4 {
        }
        "#
    );
}

#[test]
fn paths() {
    assert_format!("foo::bar::<self, baz>");
    assert_format!("self");
    assert_format!("bar");
}

#[test]
fn superflous_commas() {
    assert_format!(
        r#"
        fn foo(,,,a,,,) {
        }
        "#,
        r#"
        fn foo(a) {
        }
        "#
    );
}

#[test]
fn use_statements() {
    assert_format!(
        r#"
        use foo::bar::baz;
        use foo as bar;
        use foo::{bar as baz, biz as buz};
        "#
    );

    assert_format!(
        r#"
        use std::collections::{HashMap,,,,,,,, hash_map::*};
        use std::collections::{HashMap};
        "#,
        r#"
        use std::collections::{HashMap, hash_map::*};
        use std::collections::HashMap;
        "#
    );
}

#[test]
fn programs() {
    assert_format!(
        r#"pub fn main(){println!("The value is {}",42);}"#,
        r#"
        pub fn main() {
            println!("The value is {}", 42);
        }
        "#
    );

    assert_format!(
        r#"
        pub fn main() {
            let var = 1;
        }
        "#
    );

    assert_format!(
        r#"
        use std::collections::HashMap;

        impl Foo::Bar::Baz {
            fn this(self) {
                42
            }
        }

        impl List {
            fn append(self, item) {
                self.item = item;
            }
        }
        "#
    );

    assert_format!(
        r#"
        struct Timeout;

        async fn request(timeout) {
            let request = http::get(`http://httpstat.us/200?sleep=${timeout}`);
            let timeout = time::sleep(time::Duration::from_secs(2));

            let result = select {
                _ = timeout => Err(Timeout),
                res = request => res,
            }?;

            println!("{}", result.status());
            Ok(())
        }

        pub async fn main() {
            if let Err(Timeout) = request(1000).await {
                println("Request timed out!");
            }

            if let Err(Timeout) = request(4000).await {
                println("Request timed out!");
            }
        }
        "#
    );

    assert_format!(
        r#"
        fn main() {
            let x=1;let y=2;   x + y
        }

        fn foo() {
            let x=1;let y=2;   x + y
        }
        "#,
        r#"
        fn main() {
            let x = 1;
            let y = 2;

            x + y
        }

        fn foo() {
            let x = 1;
            let y = 2;

            x + y
        }
        "#
    );

    // Test that we keep existing line hints.
    assert_format!(
        r#"
        fn foo() {
            let x = 1;
            let y = 2;
            x + y
        }
        "#
    );

    assert_format!(
        r#"
        fn main() {
            foo!();

            1 + 2
        }
        "#
    );
}

#[test]
fn disambiguate() {
    assert_format!("path < 10");
}

#[test]
fn labeled_block() {
    assert_format!(
        r#"
        let out = 'block1: {
            'block2: {
                if value == 0 {
                    break 'block1 10;
                }
            }

            77
        };
        "#
    )
}

#[test]
fn field_generics() {
    assert_format!(
        r#"
        let a = [1, 2].iter().collect::<Vec>();
        "#
    )
}

/// A generic argument which is itself generic ends on `>>`, which lexes as a
/// shift, so the parser has to split it to close both lists.
///
/// Without that the lists stay open, the shift is parsed as an operator applied
/// to an unclosed path, and formatting writes the `>` which each list is
/// missing followed by the shift it was mistaken for.
#[test]
fn nested_generics() {
    assert_format!("let a = Vec::<Vec::<i64>>::new();");
    assert_format!("let a = A::<B::<C::<D>>>::new();");
    assert_format!("let a = A::<B::<C>, D::<E>>::new();");

    // The closing `>` of each list may also be written apart.
    assert_format!(
        "let a = Vec::<Vec::<i64> >::new();",
        "let a = Vec::<Vec::<i64>>::new();"
    );

    // What is left of a split token keeps its meaning.
    assert_format!("let a = A::<B>>= 1;", "let a = A::<B> >= 1;");

    // Shifts and comparisons which are not closing a list are untouched.
    assert_format!("let a = 8 >> 2;");
    assert_format!("let a = 1 << 3;");
    assert_format!(
        r#"
        let a = 8;
        a >>= 2;
        let b = a >= 2;
        let c = a > 2;
        "#
    );
}

#[test]
fn comments() {
    assert_format!(
        r#"
        match foo {
            // Hello World!
            () => 10,
            // Bye!
        }
        "#
    );

    assert_format!(
        r#"
        //test1
        /*test2*/
        "#
    );

    assert_format!(
        r#"
        struct Test {
            a,
            /* test1
            test2
            test 3 */
        }
        "#
    );

    // https://github.com/rune-rs/rune/issues/710
    assert_format!(
        r#"
        pub fn main() {
            if true {
                // test
            }
        }
        "#
    );

    assert_format!(
        r#"
        (/* a */);
        (/* a */ a /* b */);
        [/* a */] /* c */ /* d */;
        [/* a */ /* b */] /* c */;
        [/* a */ a /* b */];

        fn /* a */ foo(/* a */ arg /* b */) /* d */ {
        }

        struct /* a */ Struct(/* a */ arg /* b */) /* d */;
        struct /* a */ Struct(/* b */) /* d */;
        struct /* a */ Struct(/* b */ /* c */) /* d */;
        struct /* a */ Struct() /* d */;
        "#
    );

    assert_format!(
        r#"
        match self {
            // A
            Self::A => {}
            // B
            Self::B => {},
            // C
            Self::C => {},
            // D
        }
        "#,
        r#"
        match self {
            // A
            Self::A => {}
            // B
            Self::B => {}
            // C
            Self::C => {}
            // D
        }
        "#
    );
}

#[test]
fn shebang() {
    assert_format!(
        r#"
        #!/usr/bin/env -S rune run

        pub fn main() {
            println!("Hello");
        }
        "#
    );

    assert_format!(
        r#"
        #!/usr/bin/env -S rune run
        println!("Hello");
        "#
    );

    assert_format!(
        r#"
        #!/usr/bin/env -S rune run
        // Leading comment
        pub fn main() {
            let x = 1;
        }
        "#
    );

    assert_format!(
        r#"
        #!/usr/bin/env -S rune run
        "#
    );
}

#[test]
fn test_macro_function_like() {
    assert_format!(
        r#"
        println!("Hello",42,,,100);
        "#,
        r#"
        println!("Hello", 42,,, 100);
        "#,
    );

    assert_format!(
        r#"
        println!(                  );
        "#,
        r#"
        println!();
        "#,
    );

    assert_format!(
        r#"
        println!{};
        "#
    );

    // The delimiter a macro was invoked through is preserved, since the three
    // of them are interchangeable and picking one is up to the author.
    assert_format!(
        r#"
        println!["Hello",42,,,100];
        "#,
        r#"
        println!["Hello", 42,,, 100];
        "#,
    );

    assert_format!(
        r#"
        println![];
        "#
    );

    assert_format!(
        r#"
        println!{1,2,3,4,};
        "#,
        r#"
        println!{
            1,
            2,
            3,
            4,
        };
        "#,
    );

    assert_format!(
        r#"
        fn main() {
            foo!();

            1 + 2
        }
        "#
    );

    assert_format!(
        r#"
        make_function!(root_fn => {"Hello World!"});
        // NB: we put the import in the bottom to test that import resolution isn't order-dependent.
        "#
    );

    assert_format!(
        r#"
        make_function!(root_fn => {"Hello World!"});

        // NB: we put the import in the bottom to test that import resolution isn't order-dependent.
        "#
    );

    assert_format!(
        r#"
        make_function!(root_fn => {"Hello World!"});


        // NB: we put the import in the bottom to test that import resolution isn't order-dependent.
        "#,
        r#"
        make_function!(root_fn => {"Hello World!"});

        // NB: we put the import in the bottom to test that import resolution isn't order-dependent.
        "#
    );

    assert_format!(
        r#"
        println!{
            hello,,,, world { 1 + 2 },
        };
        "#,
        r#"
        println!{
            hello,,,,
            world { 1 + 2 },
        };
        "#,
    );
}

#[test]
fn glued_path_token() {
    assert_format!(
        r#"
        if ctx.features.kdump {
            if ctx.system.hw_memory < 8 * 1024 * 1024 {
                cmd_line_default.push("crashkernel=128M");
            } else {
                cmd_line_default.push("crashkernel=256M");
            }
        }
        "#
    );
}

#[test]
fn preserve_newlines() {
    assert_format!(
        r#"
        [
        ];

        [
        ];
        "#,
        r#"
        [];

        [];
        "#
    );

    assert_format!(
        r#"
        foo(
            [1, 2, 3, 4]
        );

        foo(
            [1, 2, 3, 4]
        );
        "#,
        r#"
        foo([1, 2, 3, 4]);

        foo([1, 2, 3, 4]);
        "#
    );
}

#[test]
fn runefmt_skip() {
    assert_format!(
        r#"
        #[runefmt::skip]
        let var = [
            1, 2,
            3, 4,
            5, 6,
            7, 8,
            9, 10
        ];

        let var = [
            1, 2,
            3, 4,
            5,
        ];

        #[runefmt::skip]
        let var = [
            1, 2,
            3, 4,
            5, 6,
            7, 8,
            9, 10
        ];
        "#,
        r#"
        #[runefmt::skip]
        let var = [
            1, 2,
            3, 4,
            5, 6,
            7, 8,
            9, 10
        ];

        let var = [1, 2, 3, 4, 5];

        #[runefmt::skip]
        let var = [
            1, 2,
            3, 4,
            5, 6,
            7, 8,
            9, 10
        ];
        "#
    );

    assert_format!(
        r#"
        #[runefmt::skip]
        struct     Struct     {
          }
        "#
    );

    assert_format!(
        r#"
        #[runefmt::skip] 1 +                       2
        "#
    );
}

// Test that we can format syntactically invalid sequences.
#[test]
fn test_error_patterns() {
    assert_format_with!({ "fmt.error-recovery=true" }, "let var = +/-=;",);

    assert_format_with!(
        { "fmt.error-recovery=true" },
        r#"
        let var = +/-=;

        struct Foo;
        "#
    );

    assert_format_with!(
        { "fmt.error-recovery=true" },
        r#"
        let var = +/-=; // Hi Bob

        struct Foo;
        "#
    );
}

#[test]
fn braced_expression() {
    assert_format!(
        r#"
        match yield test {
            1 => 2,
            3 => 4,
        }

        match yield {
            1 => 2,
            3 => 4,
        }
        "#
    );

    assert_format!(
        r#"
        match break test {
            1 => 2,
            3 => 4,
        }

        match break {
            1 => 2,
            3 => 4,
        }
        "#
    );

    assert_format!(
        r#"
        match return test {
            1 => 2,
            3 => 4,
        }

        match return {
            1 => 2,
            3 => 4,
        }
        "#
    );
}

#[test]
fn modifiers() {
    assert_format!(
        r#"
        pub(crate) mod iter {
        }

        pub(super) mod iter {
        }

        pub(self) mod iter {
        }

        pub(in foo::bar) mod iter {
        }

        const mod iter {
        }

        move mod iter {
        }

        async mod iter {
        }
        "#
    );
}

#[test]
fn associated_paths() {
    assert_format!(
        r#"
        struct Foo;

        impl Foo {
            fn new() {
                Self { field: 42 }
            }
        }
        "#
    );
}

#[test]
fn expressions_in_group() {
    assert_format!(
        r#"
        (match value {});

        (match value {
            _ => 2,
        });

        (if true {
        });

        (while true {
        });

        (for _ in value {
        });

        (loop {
        });

        (select {
        });
        "#
    )
}

#[test]
fn test_expanded_chain() {
    assert_format!(
        r#"
        let graph = HashMap::from_iter(abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd).bar(abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd);

        let var = 10;
        "#,
        r#"
        let graph = HashMap::from_iter(
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
            )
            .bar(
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
            );

        let var = 10;
        "#
    );

    assert_format!(
        r#"
        let graph = HashMap::from_iter(abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd, abcd);

        let var = 10;
        "#,
        r#"
        let graph = HashMap::from_iter(
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
        );

        let var = 10;
        "#
    );

    assert_format!(
        r#"
        let graph = value.foo.bar.await?(
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
        );

        let var = 10;
        "#
    );

    assert_format!(
        r#"
        let graph = value
            .foo
            .bar
            .await?(
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
                abcd,
            )
            .bar?;

        let var = 10;
        "#
    );
}

#[test]
fn fmt_indent_spaces() {
    assert_format_with!(
        { "fmt.indent=2" },
        r#"
        fn main() {
            if true {
                1
            } else {
                2
            }
        }
        "#,
        r#"
        fn main() {
          if true {
            1
          } else {
            2
          }
        }
        "#
    );
}

#[test]
fn fmt_indent_tabs() {
    assert_format_with!(
        { "fmt.indent=tab" },
        r#"
        fn main() {
            if true {
                1
            }
        }
        "#,
        "fn main() {\n\tif true {\n\t\t1\n\t}\n}",
    );
}

/// The token stream a macro is handed is written as it was, comments and all,
/// so the comments in it must not be queued as well.
///
/// Queueing them wrote them a second time after the macro call, and did it
/// again every time the output was formatted, so formatting a file repeatedly
/// grew it without bound.
#[test]
fn macro_comments_are_not_repeated() {
    assert_format!(r#"println!("{}", { /* a */ 1 });"#);
    assert_format!(r#"println!("{}", 1, { /* a */ 2 });"#);
    assert_format!(r#"println![{ /* a */ 1 }];"#);
    assert_format!(r#"println!(a /* b */ c);"#);
    assert_format!(r#"println!(a /* b */ /* c */ d);"#);
    assert_format!(r#"dbg!({ /* a */ 1 });"#);

    assert_format!(
        r#"
        println!{
            { /* a */ 1 },
        };
        "#
    );

    // A comment at either end of the stream is not inside it, so it is picked
    // up the way a comment anywhere else is, and stays where that puts it.
    assert_format!(r#"println!(/* a */ 1);"#, r#"println!(1) /* a */;"#);
    assert_format!(r#"println!(1 /* b */);"#, r#"println!(1) /* b */;"#);
    assert_format!(r#"println!(1) /* b */;"#);
}

/// A line comment in the token stream of a macro runs to the end of the line, so
/// the comma which follows it must not be moved onto that line.
#[test]
fn macro_line_comment_before_comma() {
    assert_format!("println!(\"{}\" // a\n, 1);");
    assert_format!(
        "println!{\n    a // a\n    , b\n};",
        "println!{\n    a // a\n    ,\n    b\n};"
    );
}

/// Whether something is laid out over several lines is decided by how much
/// there is to fit on one, and the layout writes a comma to close what it
/// expands. Counting that comma made the decision depend on how the source had
/// been laid out already, so laying it out again laid it out differently.
#[test]
fn width_does_not_count_a_closing_comma() {
    assert_format!(
        r#"
        {
            struct S {
                p,
                q,
            }

            let s = S { p: (|v| v)(true), q: {
                fn h(p) {
                    Ok(p)
                }

                match h({ // c683
                    false
                }) {
                    Ok(v) => v,
                    Err(e) => b"by",
                }
            } };

            (s.p, s.q)
        }
        "#
    );

    // What is between the elements still counts, so a call which does not fit
    // is still laid out over several lines.
    assert_format!(
        r#"
        let graph = HashMap::from_iter(
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
            abcd,
        );
        "#
    );
}

/// A template literal is scanned rather than parsed when formatting, since its
/// text is written back out exactly as it was found and all that is needed is
/// where it ends.
///
/// Getting that wrong took whatever followed the literal with it, and the
/// formatter then wrote out the part it thought was missing - so formatting a
/// valid file appended a stray `;` to it, and formatting it again appended
/// another. A brace which is only text used to open an expression, and an
/// escape used to lex a whole token and throw it away, which left the scan
/// somewhere else entirely.
#[test]
fn a_template_literal_ends_where_it_ends() {
    assert_format!(
        r#"
        let a = `a{b`;
        let b = `a}b`;
        let c = `x\`y`;
        let d = `a${b}c`;
        let e = `a${`b`}c`;
        let f = `a\\`;
        "#
    );
}

/// A literal which is never closed is reported, the way the other literals
/// which are never closed are, rather than being taken to run to the end of the
/// file.
#[test]
fn an_unterminated_template_literal_is_reported() {
    for source in ["let a = `x;\n", "let a = `a${b;\n", "let a = `x\\`;\n", "`"] {
        let options =
            crate::compile::Options::from_default_env().expect("constructing options from env");

        let mut diagnostics = crate::Diagnostics::new();

        let error =
            super::layout_source_with(source, crate::SourceId::EMPTY, &options, &mut diagnostics)
                .expect_err("Should not format");

        let message = rust_alloc::format!("{error}");

        assert!(
            message.contains("Unterminated template literal"),
            "{source:?}: {message}"
        );
    }
}

/// The layout puts whitespace where the language calls for it, but a construct
/// it did not understand is written out as it was found, and there it can end up
/// next to whatever was written last.
///
/// Two tokens written with nothing between them are one token when the output is
/// read back, so this used to turn `a` and `b` on separate lines into the single
/// identifier `ab` - silently, and reporting success. Formatting something which
/// does not parse is allowed to lay it out oddly; it is not allowed to change
/// what it says.
#[test]
fn tokens_are_not_run_together() {
    assert_format!(
        r#"
        a
        b
        "#,
        r#"
        a b
        "#,
    );

    assert_format!(
        r#"
        let x = a
        // c
        b;
        "#,
        r#"
        let x = a b;
        // c
        "#,
    );

    // The pairs which the grammar takes apart again are still written the way
    // they are meant to be written.
    assert_format!(
        r#"
        let a = Vec::<Vec::<i64>>::new();
        let b = || 42;
        "#
    );
}

/// A `#` which is not the start of an attribute is skipped by statement
/// recovery.
///
/// Whether it is the start of one was decided by looking at the next token past
/// any whitespace, but what actually consumes it requires the two to be glued.
/// The two only differ when whitespace is part of the input, which is how the
/// formatter parses and the compiler does not - so for `# !` recovery stopped
/// without consuming anything, and recovery which does not consume anything
/// does not recover, it spins. `rune fmt` never returned.
///
/// A regression here shows up as this test never finishing.
#[test]
fn a_stray_hash_does_not_spin() {
    for source in [
        "# !\n",
        "# [\n",
        "#\n!\n",
        "#\n[\n",
        "# ![]\n",
        "mod\n# !\n",
    ] {
        let options =
            crate::compile::Options::from_default_env().expect("constructing options from env");

        let mut diagnostics = crate::Diagnostics::new();

        // What it makes of these is not the point; that it makes anything of
        // them at all is.
        let _ =
            super::layout_source_with(source, crate::SourceId::EMPTY, &options, &mut diagnostics);
    }
}

/// How much whitespace was written between two tokens is not something the
/// layout carries over - it decides that itself.
///
/// `is not` is the one operator written as two words, and it was written out as
/// a single span, which carried whatever had been written between them. So
/// `a is  not b` came back with the two spaces, and `a is` followed by `not b`
/// on the next line came back with the operator split over two lines.
#[test]
fn an_operator_is_spaced_the_way_the_layout_says() {
    assert_format!(
        r#"
        let a = b  is  not  c;
        let d = e is	not f;
        let g = 1  +  2;
        "#,
        r#"
        let a = b is not c;
        let d = e is not f;
        let g = 1 + 2;
        "#,
    );

    // A comment between the two halves is written once and stays where it was.
    assert_format!(
        r#"
        let a = b is /* x */ not c;
        let d = e /* y */ is not f;
        let g = h is not /* z */ i;
        "#
    );
}

/// How the source it was given was spaced is not something the layout carries
/// over anywhere, not just across an operator.
///
/// A construct which was not understood is written back out as it was found, and
/// so is the token stream of a macro, so this is over shapes which do parse.
#[test]
fn spacing_is_decided_by_the_layout() {
    assert_format!(
        r#"
        fn  f ( a ,  b )  {
            let  x  =  a  +  b ;
            let  y  =  [ 1 ,  2 ] ;
            let  z  =  #{ k :  1 } ;
            let  w  =  ( 1 ,  2 ) ;
            let  v  =  y [ 0 ] ;
            let  u  =  z . k ;
            let  t  =  f ( 1 ,  2 ) ;
            if  a  ==  b  {
                x  +=  1 ;
            }  else  {
                x  -=  1 ;
            }
            for  i  in  0 .. 3  {
                x  *=  i ;
            }
            while  a  <  b  {
                break ;
            }
            match  x  {
                1  =>  2 ,
                _  =>  3 ,
            }
        }
        "#,
        r#"
        fn f(a, b) {
            let x = a + b;
            let y = [1, 2];
            let z = #{ k: 1 };
            let w = (1, 2);
            let v = y[0];
            let u = z.k;
            let t = f(1, 2);
            if a == b {
                x += 1;
            } else {
                x -= 1;
            }
            for i in 0..3 {
                x *= i;
            }
            while a < b {
                break;
            }
            match x {
                1 => 2,
                _ => 3,
            }
        }
        "#,
    );
}

/// A delimiter which is never closed, or one which closes nothing, is reported
/// rather than formatted.
///
/// The grammar recovers from these, and the formatter wrote out the closing
/// delimiter each node expects whether or not it was there, so `(((` came back
/// as `((()))` and `let a = (1;` as `let a = (1);` - reporting success, and
/// saying something the source did not.
#[test]
fn unbalanced_delimiters_are_reported() {
    for source in [
        "(((",
        "let a = (1;",
        "let a = (1;\n",
        "let a = [1, 2;\n",
        "fn f() {\n",
        "fn f() { let a = (1; }\n",
        "let a = 1);\n",
        "}\n",
        "let a = (1];\n",
    ] {
        let options =
            crate::compile::Options::from_default_env().expect("constructing options from env");

        let mut diagnostics = crate::Diagnostics::new();

        let result =
            super::layout_source_with(source, crate::SourceId::EMPTY, &options, &mut diagnostics);

        assert!(result.is_err(), "{source:?}: formatted as {result:?}");
    }
}

/// Balanced delimiters, including ones which are only there inside strings,
/// comments and template literals, still format.
#[test]
fn balanced_delimiters_still_format() {
    assert_format!(
        r#"
        let a = ((1 + 2) * [3, 4][0]);
        let b = "(((";
        let c = `{(}`;
        // ((
        fn f() {
            g(#{ x: 1 })
        }
        "#
    );
}

/// Constants in an impl block are laid out like the items around them, with
/// their visibility, attributes and doc comments kept where they were. The
/// formatted output is formatted once more to show that it is left alone.
#[test]
fn fmt_impl_constants() {
    assert_format!(
        r#"
        pub struct Color(a, b, c, d);
        impl Color {
          /// Red.
          pub const RED=Color(255,0,0,255);
            const   X = 1  ;
          #[doc = "y"]
          const Y = Self::X+1;
          fn red() { Self::RED }
        }
        "#,
        r#"
        pub struct Color(a, b, c, d);
        impl Color {
            /// Red.
            pub const RED = Color(255, 0, 0, 255);
            const X = 1;
            #[doc = "y"]
            const Y = Self::X + 1;
            fn red() {
                Self::RED
            }
        }
        "#
    );

    assert_format!(
        r#"
        pub struct Color(a, b, c, d);
        impl Color {
            /// Red.
            pub const RED = Color(255, 0, 0, 255);
            const X = 1;
            #[doc = "y"]
            const Y = Self::X + 1;
            fn red() {
                Self::RED
            }
        }
        "#
    );
}

#[test]
fn line_comment_before_closing_token() {
    assert_format!(
        r#"
        struct X { // empty
        }
        "#,
        r#"
        struct X { // empty
        }
        "#
    );
}

/// The compiler skips whitespace here, so the formatter must parse it the same
/// way rather than split the expression into two.
#[test]
fn whitespace_inside_a_token_pair() {
    assert_format!(
        r#"
        fn main() {
            dbg! (1);
            let a = # {b: 1};
            x
        }
        "#,
        r#"
        fn main() {
            dbg!(1);
            let a = #{ b: 1 };
            x
        }
        "#
    );
}
