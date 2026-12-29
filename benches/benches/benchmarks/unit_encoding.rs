use criterion::Criterion;
use rune::runtime::unit::{Endian, UnitLimits};
use rune::{Context, Options, Unit};

criterion::criterion_group!(benches, unit_encoding);

const SOURCE: &str = r#"
struct Point { x, y, z }

enum Expr {
    Lit(value),
    Add { left, right },
    Empty,
}

const SCALE = #{ factor: 3, offset: 7, limit: 100 };

fn eval_point(point, scale) {
    let total = 0;

    for i in 0..10 {
        total += (point.x + point.y + point.z + i) * scale;
    }

    total + SCALE.offset
}

pub fn main() {
    let p = Point { z: 3, y: 2, x: 1 };
    let msg = format!("{:?}|{:>5}|{:.2}", p.x, eval_point(p, SCALE.factor), 2.5);
    match Expr::Empty {
        Expr::Empty => msg,
        _ => "other",
    }
}
"#;

fn compile(debug_info: bool) -> Unit {
    let context = Context::with_default_modules().expect("context");
    let mut sources = crate::sources(SOURCE);
    let mut options = Options::default();
    options.debug_info(debug_info);

    rune::prepare(&mut sources)
        .with_context(&context)
        .with_options(&options)
        .build()
        .expect("compile")
}

fn unit_encoding(c: &mut Criterion) {
    let unit = compile(true);
    let limits = UnitLimits::default();
    let mut no_debug = limits;
    no_debug.debug = false;

    let native = unit.encode(&limits).expect("encode native");
    let foreign = unit
        .encode_with_endian(&limits, Endian::NATIVE.opposite())
        .expect("encode foreign");
    let stripped = unit.encode(&no_debug).expect("encode without debug");

    c.bench_function("unit_encoding_encode_with_debug", |b| {
        b.iter(|| unit.encode(&limits).expect("encode"));
    });

    c.bench_function("unit_encoding_decode_with_debug", |b| {
        b.iter(|| Unit::decode(&native, &limits).expect("decode"));
    });

    c.bench_function("unit_encoding_decode_foreign_endian", |b| {
        b.iter(|| Unit::decode(&foreign, &limits).expect("decode foreign"));
    });

    c.bench_function("unit_encoding_decode_without_debug", |b| {
        b.iter(|| Unit::decode(&stripped, &no_debug).expect("decode stripped"));
    });
}
