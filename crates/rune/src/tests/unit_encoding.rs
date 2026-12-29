//! Tests for the portable, bounded, deterministic unit container format.
//!
//! Hashers are seeded once per process, so two maps built the same way iterate
//! the same way for as long as the process lives. Encoding a unit twice and
//! comparing the two can therefore pass with a hash map in it, which is why the
//! order of each map is checked explicitly as well.

prelude!();

use crate::alloc::Vec;
use crate::runtime::inst::Kind;
use crate::runtime::unit::{Endian, Logic, UnitLimits};
use crate::runtime::{ConstNodeKind, ConstValueBuf, Inline, Inst, OwnedTuple, StaticString};
use crate::Unit;

/// The fields are declared out of order, and there are enough of them that a
/// hash map has next to no chance of iterating over them in order.
const SOURCE: &str = r#"
struct Wide { m, c, k, a, p, e, o, b, n, d, l, f, j, g, i, h }

enum Shape {
    Circle { z, y, x, w, v, u, t, s, r, q },
    Empty,
}

const LIMITS = #{ upper: 10, lower: 1, middle: 5 };

fn area(shape) {
    match shape {
        Shape::Circle { z, y, .. } => z * y,
        _ => LIMITS.lower,
    }
}

fn first(wide) { wide.a }
fn second(wide) { wide.b }
fn third(wide) { if wide.c > 1 { first(wide) } else { second(wide) } }

pub fn main(wide) {
    let total = 0;

    for n in 0..LIMITS.upper {
        total += third(wide) + n;
    }

    total += [3, 2, 1].iter().map(|n| n + 1).filter(|n| n > 2).rev().count();
    host::one(total) + host::two(total) + area(Shape::Empty)
}
"#;

/// Enough functions that a hash map would not iterate over them in order.
const DECLARATIONS: &str = r#"
mod host {
    fn one(n);
    fn two(n);
    fn three(n);
    fn four(n);
    fn five(n);
    fn six(n);
    fn seven(n);
    fn eight(n);
}
"#;

fn compile() -> Result<Unit> {
    let context = Context::with_default_modules()?;
    let mut sources = Sources::new();
    sources.insert(Source::new("main.rn", SOURCE)?)?;
    sources.insert(Source::new("host.d.rn", DECLARATIONS)?)?;

    let mut options = Options::default();
    options.debug_info(true);

    Ok(prepare(&mut sources)
        .with_context(&context)
        .with_options(&options)
        .build()?)
}

fn insert_header_entry(bytes: &[u8], key: u16, value: &[u8]) -> Result<Vec<u8>> {
    let header_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let header_end = 16 + header_len;
    let header = &bytes[16..header_end];
    let body = &bytes[header_end..];

    let mut new_header = Vec::new();
    let mut cursor = 0usize;
    let mut inserted = false;

    while cursor < header.len() {
        let entry_key = u16::from_le_bytes(header[cursor..cursor + 2].try_into().unwrap());
        let entry_len =
            u16::from_le_bytes(header[cursor + 2..cursor + 4].try_into().unwrap()) as usize;
        let next = cursor + 4 + entry_len;

        if !inserted && key < entry_key {
            new_header.try_extend_from_slice(&key.to_le_bytes())?;
            new_header.try_extend_from_slice(&(value.len() as u16).to_le_bytes())?;
            new_header.try_extend_from_slice(value)?;
            inserted = true;
        }

        new_header.try_extend_from_slice(&header[cursor..next])?;
        cursor = next;
    }

    if !inserted {
        new_header.try_extend_from_slice(&key.to_le_bytes())?;
        new_header.try_extend_from_slice(&(value.len() as u16).to_le_bytes())?;
        new_header.try_extend_from_slice(value)?;
    }

    let mut out = Vec::new();
    out.try_extend_from_slice(&bytes[..12])?;
    out.try_extend_from_slice(&(new_header.len() as u32).to_le_bytes())?;
    out.try_extend_from_slice(&new_header)?;
    out.try_extend_from_slice(body)?;
    Ok(out)
}

fn find_header_entry_offset(bytes: &[u8], target: u16) -> Option<usize> {
    let header_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let header_end = 16 + header_len;
    let mut cursor = 16usize;

    while cursor < header_end {
        let key = u16::from_le_bytes(bytes[cursor..cursor + 2].try_into().unwrap());
        let len = u16::from_le_bytes(bytes[cursor + 2..cursor + 4].try_into().unwrap()) as usize;

        if key == target {
            return Some(cursor + 4);
        }

        cursor += 4 + len;
    }

    None
}

/// Without this a cached `.rnc` file differs each time it is written, and
/// cannot be compared or found by its checksum.
#[test]
fn the_same_source_is_encoded_the_same_way() -> Result<()> {
    let first = compile()?;
    let second = compile()?;
    let limits = UnitLimits::default();

    assert_eq!(first.encode(&limits)?, second.encode(&limits)?);
    Ok(())
}

/// Without this the fields of a type are encoded in the order of a hash map,
/// which differs across processes.
#[test]
fn fields_are_encoded_in_order_of_their_name() -> Result<()> {
    let unit = compile()?;
    let bytes = unit.encode(&UnitLimits::default())?;

    let wide = (b'a'..=b'p').zip([3, 7, 1, 9, 5, 11, 13, 15, 14, 12, 2, 10, 0, 8, 6, 4]);
    let wide = wide
        .flat_map(|(name, index)| [1, 0, 0, 0, name, index, 0, 0, 0])
        .collect::<rust_alloc::vec::Vec<u8>>();

    assert!(
        bytes.windows(wide.len()).any(|window| window == wide),
        "{bytes:?}"
    );
    Ok(())
}

/// Without this the maps in debug information are encoded in hash map order,
/// which differs across processes.
#[test]
fn debug_information_is_in_order() -> Result<()> {
    let unit = compile()?;
    let debug = unit.debug_info().context(Message::MissingDebugInfo)?;

    assert!(debug.instructions.len() >= 5);
    assert!(debug.functions.len() >= 5);
    assert!(debug.functions_rev.len() >= 5);
    assert!(debug.hash_to_ident.len() >= 5);
    assert!(debug.declared.len() >= 5);

    assert!(debug.instructions.keys().is_sorted());
    assert!(debug.functions.keys().is_sorted());
    assert!(debug.functions_rev.keys().is_sorted());
    assert!(debug.hash_to_ident.keys().is_sorted());
    assert!(debug.declared.keys().is_sorted());
    Ok(())
}

/// Without this debug information read from a `.rnc` file differs from what was
/// written to it.
#[test]
fn debug_information_survives_being_encoded() -> Result<()> {
    let unit = compile()?;
    let debug = unit.debug_info().context(Message::MissingDebugInfo)?;
    let limits = UnitLimits::default();

    let bytes = unit.encode(&limits)?;
    let from_unit = Unit::decode(&bytes, &limits)?;
    let from_bytes = from_unit.debug_info().unwrap();

    assert_eq!(format!("{debug:?}"), format!("{from_bytes:?}"));
    Ok(())
}

/// Without this a `.rnc` file cannot be decoded when a script formats values
/// with omitted width or precision fields.
#[test]
fn a_format_specification_survives_being_encoded() -> Result<()> {
    let context = Context::with_default_modules()?;

    let mut sources = sources! {
        entry => {
            pub fn main() {
                format!("{:?}|{:>5}|{:.2}|{:+08.3}", "a", 1, 1.5, 2.5)
            }
        }
    };

    let limits = UnitLimits::default();
    let unit = prepare(&mut sources).with_context(&context).build()?;
    let bytes = unit.encode(&limits)?;
    let unit = Arc::try_new(Unit::decode(&bytes, &limits)?)?;

    let mut vm = Vm::new(Arc::try_new(context.runtime()?)?, unit);
    let output: String = from_value(vm.call(["main"], ())?)?;
    assert_eq!(output, "\"a\"|    1|1.50|+002.500");
    Ok(())
}

/// Without this a loader cannot skip or strip debug information cleanly when
/// configured with `debug = false`.
#[test]
fn debug_can_be_skipped_or_omitted() -> Result<()> {
    let unit = compile()?;
    let limits = UnitLimits::default();
    let bytes = unit.encode(&limits)?;

    let limits = limits.with_debug(false);
    let decoded = Unit::decode(&bytes, &limits)?;
    assert!(decoded.debug_info().is_none());

    let stripped = unit.encode(&limits)?;
    assert!(stripped.len() < bytes.len());
    assert_eq!(decoded.encode(&limits)?, stripped);
    assert!(Unit::decode(&stripped, &UnitLimits::default())?
        .debug_info()
        .is_none());
    Ok(())
}

/// Without this, hash map insertion order could leak into the encoded unit
/// bytes.
#[test]
fn map_insertion_order_does_not_change_the_container() -> Result<()> {
    let mut a = Logic::default();
    let mut b = Logic::default();

    for i in 0..100u64 {
        a.constants
            .try_insert(Hash::new(i), crate::to_const_value(i)?)?;
    }

    for i in (0..100u64).rev() {
        b.constants
            .try_insert(Hash::new(i), crate::to_const_value(i)?)?;
    }

    let limits = UnitLimits::default();
    let a = Unit::from_parts(a, None)?.encode(&limits)?;
    let b = Unit::from_parts(b, None)?.encode(&limits)?;

    assert_eq!(a, b);
    assert_eq!(Unit::decode(&a, &limits)?.encode(&limits)?, a);
    Ok(())
}

/// Without this, encoding or decoding a unit produced on a machine with the
/// opposite byte order would corrupt operands or fail to execute.
#[test]
fn foreign_endian_units_are_translated_on_load() -> Result<()> {
    let context = Context::with_default_modules()?;

    let mut sources = sources! {
        entry => {
            struct Pair { a, b }

            const OFFSET = 10;

            fn add_pair(pair, scale) {
                let total = 0;

                for i in 0..3 {
                    total += (pair.a + pair.b + i) * scale;
                }

                total
            }

            pub fn main() {
                let p = Pair { b: 4, a: 2 };
                let f = |n| n + OFFSET;
                let value = f(add_pair(p, 2));
                format!("{value}:{:.2}", 3.5)
            }
        }
    };

    let mut options = Options::default();
    options.debug_info(true);

    let unit = prepare(&mut sources)
        .with_context(&context)
        .with_options(&options)
        .build()?;
    let limits = UnitLimits::default();

    let native_bytes = unit.encode(&limits)?;
    let foreign_bytes = unit.encode_with_endian(&limits, Endian::NATIVE.opposite())?;
    assert_ne!(native_bytes, foreign_bytes);

    let decoded = Unit::decode(&foreign_bytes, &limits)?;
    assert_eq!(decoded.encode(&limits)?, native_bytes);

    let mut vm = Vm::new(Arc::try_new(context.runtime()?)?, Arc::try_new(decoded)?);
    let output: String = from_value(vm.call(["main"], ())?)?;
    assert_eq!(output, "52:3.50");
    Ok(())
}

/// Without this, adding optional advisory header keys would break older
/// loaders, or unknown critical keys and unsorted entries would be accepted.
#[test]
fn unknown_optional_header_entries_are_skipped_and_critical_ones_rejected() -> Result<()> {
    let unit = compile()?;
    let limits = UnitLimits::default();
    let bytes = unit.encode(&limits)?;

    // Optional key (high bit clear) is skipped cleanly.
    let with_optional = insert_header_entry(&bytes, 0x0042, b"meta")?;
    let decoded = Unit::decode(&with_optional, &limits)?;
    assert_eq!(decoded.encode(&limits)?, bytes);

    // Unknown critical key (high bit set) is rejected.
    let with_critical = insert_header_entry(&bytes, 0x80ff, &[1, 2, 3])?;
    let error = Unit::decode(&with_critical, &limits).unwrap_err();
    assert!(error.is_invalid(), "{error}");

    // Duplicate header key is rejected.
    let with_duplicate = insert_header_entry(&bytes, 0x8001, &[0])?;
    let error = Unit::decode(&with_duplicate, &limits).unwrap_err();
    assert!(error.is_invalid(), "{error}");

    Ok(())
}

/// Without iterative encoding, decoding, and validation, deeply nested
/// constants built with raised limits would overflow the native call stack.
#[cfg(feature = "std")]
#[test]
fn raised_constant_limits_round_trip_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let constants = UnitLimits::DEFAULT.constants().with_max_depth(10_000);
            let limits = UnitLimits::default().with_constants(constants);

            let mut kinds = Vec::new();

            for _ in 1..10_000 {
                kinds
                    .try_push(ConstNodeKind::Instance {
                        hash: OwnedTuple::HASH,
                        variant_hash: Hash::EMPTY,
                        fields: 1,
                    })
                    .unwrap();
            }

            kinds.try_push(ConstNodeKind::Inline(Inline::Unit)).unwrap();
            let value = ConstValueBuf::from_kinds(kinds, &limits.constants()).unwrap();

            let mut logic = Logic::default();
            logic.globals.try_push(Some(value)).unwrap();
            let unit = Unit::from_parts(logic, None).unwrap();

            let bytes = unit.encode(&limits).unwrap();
            assert!(Unit::decode(&bytes, &UnitLimits::default())
                .unwrap_err()
                .is_limit());
            assert!(unit.encode(&UnitLimits::default()).unwrap_err().is_limit());

            let decoded = Unit::decode(&bytes, &limits).unwrap();
            assert_eq!(decoded.encode(&limits).unwrap(), bytes);

            // A forged low depth declaration cannot bypass body validation.
            let mut forged = bytes;
            let depth_offset = find_header_entry_offset(&forged, 0x8004).unwrap();
            forged[depth_offset..depth_offset + 4].copy_from_slice(&1u32.to_le_bytes());
            assert!(Unit::decode(&forged, &limits).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Without checking header high-water marks before allocating, incompatible
/// containers could allocate body buffers before failing.
#[test]
fn header_limits_are_checked_before_body_allocations() -> Result<()> {
    let unit = compile()?;
    let bytes = unit.encode(&UnitLimits::default())?;

    for case in 0..3 {
        let limits = match case {
            0 => UnitLimits::default().with_max_bytes(bytes.len() - 1),
            1 => UnitLimits::default().with_max_items(0),
            _ => {
                let constants = UnitLimits::DEFAULT.constants().with_max_nodes(0);
                UnitLimits::default().with_constants(constants)
            }
        };

        let result = alloc::limit::with(0, || Unit::decode(&bytes, &limits)).call();
        assert!(result.unwrap_err().is_limit());
    }

    Ok(())
}

/// Without accurate budget charging, encoding or decoding could hit an
/// unexpected allocator error instead of failing with a limit error.
#[test]
fn allocation_budgets_cover_output_and_temporary_buffers() -> Result<()> {
    let unit = compile()?;
    let bytes = unit.encode(&UnitLimits::default())?;

    for memory in [0, 1, 64, 256, 1024, 4096, 65536, 1 << 20] {
        let limits = UnitLimits::default().with_max_memory(memory);

        let result = alloc::limit::with(memory, || Unit::decode(&bytes, &limits)).call();
        if let Err(error) = result {
            assert!(!error.is_alloc(), "{memory}: {error}");
        }

        let result = alloc::limit::with(memory, || unit.encode(&limits)).call();
        if let Err(error) = result {
            assert!(!error.is_alloc(), "{memory}: {error}");
        }
    }

    Ok(())
}

/// Without bounds checking every read and length prefix, truncated or mutated
/// inputs could panic while decoding.
#[test]
fn truncated_or_mutated_containers_never_panic() -> Result<()> {
    let mut sources = sources! {
        entry => {
            pub fn main() {
                let n = 2;
                if n == 1 { "yes" } else { "no" }
            }
        }
    };

    let unit = prepare(&mut sources).build()?;
    let limits = UnitLimits::default()
        .with_debug(false)
        .with_max_memory(1 << 20)
        .with_max_items(4096);

    let bytes = unit.encode(&limits)?;
    Unit::decode(&bytes, &limits)?;

    for len in 0..bytes.len() {
        assert!(Unit::decode(&bytes[..len], &limits).is_err(), "{len}");
    }

    let mut bad = bytes.try_clone()?;

    for index in 0..bad.len() {
        let original = bad[index];

        for byte in [0, 1, 127, 255] {
            bad[index] = byte;
            let _ = Unit::decode(&bad, &limits);
        }

        bad[index] = original;
    }

    bad.try_push(0)?;
    assert!(Unit::decode(&bad, &limits).is_err());
    Ok(())
}

/// Without honoring caller-supplied node limits, a valid wide constant built
/// above the default limit could not be decoded back.
#[test]
fn large_flat_constants_use_the_callers_node_limit() -> Result<()> {
    let constants = UnitLimits::DEFAULT.constants().with_max_nodes(70_001);
    let limits = UnitLimits::default().with_constants(constants);

    let mut kinds = Vec::new();
    kinds.try_push(ConstNodeKind::Instance {
        hash: OwnedTuple::HASH,
        variant_hash: Hash::EMPTY,
        fields: 70_000,
    })?;

    for _ in 0..70_000 {
        kinds.try_push(ConstNodeKind::Inline(Inline::Unit))?;
    }

    let value = ConstValueBuf::from_kinds(kinds, &limits.constants()).unwrap();
    let mut logic = Logic::default();
    logic.globals.try_push(Some(value))?;
    let unit = Unit::from_parts(logic, None)?;

    let bytes = unit.encode(&limits)?;
    assert!(Unit::decode(&bytes, &UnitLimits::default())
        .unwrap_err()
        .is_limit());
    assert_eq!(Unit::decode(&bytes, &limits)?.encode(&limits)?, bytes);
    Ok(())
}

/// Without validating opcodes, jump targets, and table slots during decode, a
/// crafted unit could execute invalid instructions or fail mid-run.
#[test]
fn invalid_opcode_jump_and_table_index_are_rejected() -> Result<()> {
    let limits = UnitLimits::default();

    for kind in [
        Kind::Allocate { size: 0 },
        Kind::Jump { jump: 0 },
        Kind::String {
            slot: 0,
            out: Output::discard(),
        },
    ] {
        let mut logic = Logic::default();
        logic.storage.encode(Inst::new(kind)).unwrap();
        logic
            .static_strings
            .try_push(Arc::try_new(StaticString::new("x")?)?)?;

        let mut bytes = Unit::from_parts(logic, None)?.encode(&limits)?;
        Unit::decode(&bytes, &limits)?;

        let header_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        // Skip preamble, TLV header, instruction count, and byte length.
        let op_offset = 16 + header_len + 8;

        match kind {
            Kind::Allocate { .. } => bytes[op_offset] = 255,
            _ => bytes[op_offset + 1..op_offset + 5].copy_from_slice(&u32::MAX.to_le_bytes()),
        }

        assert!(Unit::decode(&bytes, &limits).is_err());
    }

    Ok(())
}

/// Without enforcing declared high-water marks against forged body counts, an
/// attacker could trigger oversized allocations on decode.
#[test]
fn oversized_and_forged_lengths_do_not_allocate() -> Result<()> {
    let limits = UnitLimits::default();
    let mut bytes = Unit::default().encode(&limits)?;
    let header_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let body_offset = 16 + header_len;

    bytes[body_offset..body_offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());

    let result = alloc::limit::with(0, || Unit::decode(&bytes, &limits)).call();
    assert!(result.unwrap_err().is_limit());
    Ok(())
}

/// Without a zero-allocation path for empty units, decoding an empty container
/// would waste memory budget on empty tables.
#[test]
fn empty_container_decodes_with_zero_allocation_budget() -> Result<()> {
    let bytes = Unit::default().encode(&UnitLimits::default())?;
    assert_eq!(&bytes[..8], b"RUNEUNIT");

    let limits = UnitLimits::default().with_max_memory(0);
    alloc::limit::with(0, || Unit::decode(&bytes, &limits)).call()?;
    Ok(())
}
