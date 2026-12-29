//! Check that compile and format time grows linearly with the size of the input.
//!
//! Timing depends on the machine, so these tests do not run by default. Run them
//! in release mode, one at a time:
//!
//! ```sh
//! cargo test --release -p rune --features fmt --test scaling -- --ignored --test-threads=1
//! ```
//!
//! Each case compares a small input with one which is `GROWTH` times larger, so
//! no absolute time is involved.

#![cfg(feature = "fmt")]

use std::time::{Duration, Instant};

use rune::{Source, Sources};

const SMALL: usize = 4_000;
const GROWTH: u32 = 8;
/// Linear work gives a ratio close to `GROWTH`, quadratic work close to
/// `GROWTH * GROWTH`.
const LIMIT: f64 = 24.0;

fn sources(source: &str) -> Sources {
    let mut sources = Sources::new();
    sources.insert(Source::memory(source).unwrap()).unwrap();
    sources
}

/// The fastest of three runs, to leave out most of the noise.
fn fastest(mut f: impl FnMut()) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .unwrap()
}

fn check(what: &str, input: fn(usize) -> String, run: fn(&str)) {
    let [small, large] = [SMALL, SMALL * GROWTH as usize].map(|n| {
        let source = input(n);
        fastest(|| run(&source))
    });

    let ratio = large.as_secs_f64() / small.as_secs_f64();
    println!("{what}: {small:?} -> {large:?}, ratio {ratio:.1}");

    assert!(
        ratio < LIMIT,
        "{what}: {GROWTH} times the input took {ratio:.1} times as long ({small:?} -> {large:?})"
    );
}

fn format(source: &str) {
    rune::fmt::prepare(&sources(source)).format().unwrap();
}

fn compile(source: &str) {
    rune::prepare(&mut sources(source)).build().unwrap();
}

fn items(n: usize, item: fn(usize) -> String) -> String {
    (0..n).map(item).collect()
}

fn object(n: usize) -> String {
    let keys = items(n, |i| format!("    k{i}: {i},\n"));
    format!("pub fn main() {{\n    #{{\n{keys}    }}\n}}\n")
}

fn vector(n: usize) -> String {
    let values = items(n, |_| String::from("    1,\n"));
    format!("pub fn main() {{\n    [\n{values}    ]\n}}\n")
}

fn lets(n: usize) -> String {
    let body = items(n, |i| format!("    let v{i} = {i};\n"));
    format!("pub fn main() {{\n{body}}}\n")
}

fn commented_lets(n: usize) -> String {
    let body = items(n, |i| format!("    // v{i}\n    let v{i} = {i};\n"));
    format!("pub fn main() {{\n{body}}}\n")
}

fn calls(n: usize) -> String {
    let body = items(n, |i| format!("    f({i});\n"));
    format!("fn f(_) {{}}\n\npub fn main() {{\n{body}}}\n")
}

fn consts(n: usize) -> String {
    items(n, |i| format!("const C{i} = {i};\n"))
}

macro_rules! cases {
    ($($name:ident => $run:ident($input:ident),)*) => {
        $(
            #[test]
            #[ignore = "timing test, see the module documentation"]
            fn $name() {
                check(stringify!($name), $input, $run);
            }
        )*
    };
}

cases! {
    format_object => format(object),
    format_vector => format(vector),
    format_lets => format(lets),
    format_commented_lets => format(commented_lets),
    format_calls => format(calls),
    format_consts => format(consts),
    compile_object => compile(object),
    compile_vector => compile(vector),
    compile_lets => compile(lets),
    compile_calls => compile(calls),
    compile_consts => compile(consts),
}
