//! Port of the Computer Language Benchmarks Game n-body benchmark.
//!
//! Adapted from the Lua implementation contributed by Mike Pall and modified by
//! Geoff Leyland.

use std::hint::black_box;

use criterion::Criterion;
use rune::Hash;

criterion::criterion_group!(benches, nbody_1000);

fn nbody_1000(b: &mut Criterion) {
    let mut vm = rune_vm! {
        const PI = 3.141592653589793;
        const SOLAR_MASS = 4.0 * PI * PI;
        const DAYS_PER_YEAR = 365.24;

        struct Body {
            x,
            y,
            z,
            vx,
            vy,
            vz,
            mass,
        }

        fn bodies() {
            [
                // Sun
                Body {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    vx: 0.0,
                    vy: 0.0,
                    vz: 0.0,
                    mass: SOLAR_MASS,
                },
                // Jupiter
                Body {
                    x: 4.84143144246472090e+00,
                    y: -1.16032004402742839e+00,
                    z: -1.03622044471123109e-01,
                    vx: 1.66007664274403694e-03 * DAYS_PER_YEAR,
                    vy: 7.69901118419740425e-03 * DAYS_PER_YEAR,
                    vz: -6.90460016972063023e-05 * DAYS_PER_YEAR,
                    mass: 9.54791938424326609e-04 * SOLAR_MASS,
                },
                // Saturn
                Body {
                    x: 8.34336671824457987e+00,
                    y: 4.12479856412430479e+00,
                    z: -4.03523417114321381e-01,
                    vx: -2.76742510726862411e-03 * DAYS_PER_YEAR,
                    vy: 4.99852801234917238e-03 * DAYS_PER_YEAR,
                    vz: 2.30417297573763929e-05 * DAYS_PER_YEAR,
                    mass: 2.85885980666130812e-04 * SOLAR_MASS,
                },
                // Uranus
                Body {
                    x: 1.28943695621391310e+01,
                    y: -1.51111514016986312e+01,
                    z: -2.23307578892655734e-01,
                    vx: 2.96460137564761618e-03 * DAYS_PER_YEAR,
                    vy: 2.37847173959480950e-03 * DAYS_PER_YEAR,
                    vz: -2.96589568540237556e-05 * DAYS_PER_YEAR,
                    mass: 4.36624404335156298e-05 * SOLAR_MASS,
                },
                // Neptune
                Body {
                    x: 1.53796971148509165e+01,
                    y: -2.59193146099879641e+01,
                    z: 1.79258772950371181e-01,
                    vx: 2.68067772490389322e-03 * DAYS_PER_YEAR,
                    vy: 1.62824170038242295e-03 * DAYS_PER_YEAR,
                    vz: -9.51592254519715870e-05 * DAYS_PER_YEAR,
                    mass: 5.15138902046611451e-05 * SOLAR_MASS,
                },
            ]
        }

        fn advance(bodies, nbody, dt) {
            for i in 0..nbody {
                let bi = bodies[i];
                let bix = bi.x;
                let biy = bi.y;
                let biz = bi.z;
                let bimass = bi.mass;
                let bivx = bi.vx;
                let bivy = bi.vy;
                let bivz = bi.vz;

                for j in i + 1..nbody {
                    let bj = bodies[j];
                    let dx = bix - bj.x;
                    let dy = biy - bj.y;
                    let dz = biz - bj.z;
                    let mag = (dx * dx + dy * dy + dz * dz).sqrt();
                    let mag = dt / (mag * mag * mag);
                    let bm = bj.mass * mag;
                    bivx -= dx * bm;
                    bivy -= dy * bm;
                    bivz -= dz * bm;
                    let bm = bimass * mag;
                    bj.vx += dx * bm;
                    bj.vy += dy * bm;
                    bj.vz += dz * bm;
                }

                bi.vx = bivx;
                bi.vy = bivy;
                bi.vz = bivz;
                bi.x = bix + dt * bivx;
                bi.y = biy + dt * bivy;
                bi.z = biz + dt * bivz;
            }
        }

        fn energy(bodies, nbody) {
            let e = 0.0;

            for i in 0..nbody {
                let bi = bodies[i];
                let vx = bi.vx;
                let vy = bi.vy;
                let vz = bi.vz;
                let bim = bi.mass;
                e += 0.5 * bim * (vx * vx + vy * vy + vz * vz);

                for j in i + 1..nbody {
                    let bj = bodies[j];
                    let dx = bi.x - bj.x;
                    let dy = bi.y - bj.y;
                    let dz = bi.z - bj.z;
                    let distance = (dx * dx + dy * dy + dz * dz).sqrt();
                    e -= (bim * bj.mass) / distance;
                }
            }

            e
        }

        fn offset_momentum(b, nbody) {
            let px = 0.0;
            let py = 0.0;
            let pz = 0.0;

            for i in 0..nbody {
                let bi = b[i];
                let bim = bi.mass;
                px += bi.vx * bim;
                py += bi.vy * bim;
                pz += bi.vz * bim;
            }

            b[0].vx = -px / SOLAR_MASS;
            b[0].vy = -py / SOLAR_MASS;
            b[0].vz = -pz / SOLAR_MASS;
        }

        pub fn main(n) {
            let bodies = bodies();
            let nbody = bodies.len();
            offset_momentum(bodies, nbody);
            let e1 = energy(bodies, nbody);

            for _ in 0..n {
                advance(bodies, nbody, 0.01);
            }

            let e2 = energy(bodies, nbody);
            (e1, e2)
        }
    };

    let entry = Hash::type_hash(["main"]);
    let (e1, e2): (f64, f64) = rune::from_value(vm.call(entry, (1000,)).expect("failed call"))
        .expect("expected (f64, f64)");
    assert!((e1 - -0.169075164).abs() < 1e-9, "unexpected e1: {e1}");
    assert!((e2 - -0.169087605).abs() < 1e-9, "unexpected e2: {e2}");

    b.bench_function("nbody_1000", |b| {
        b.iter(|| black_box(vm.call(entry, (1000,)).expect("failed call")));
    });
}
