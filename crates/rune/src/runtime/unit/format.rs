//! Version 1 unit container format.
//!
//! A container consists of a portable 16-byte little-endian preamble, an
//! extensible key-value header containing a section index, and independently
//! addressable execution and debug sections.
//!
//! # Preamble (fixed little-endian, 16 bytes)
//!
//! | Offset | Field | Representation |
//! | --- | --- | --- |
//! | 0 | Magic | Eight bytes, `RUNEUNIT` |
//! | 8 | Major version | `u32` LE, currently `1` |
//! | 12 | Header byte length | `u32` LE |
//!
//! # Extensible Header
//!
//! The header is a sequence of `(key: u16 LE, value_len: u16 LE, value: [u8; value_len])`
//! entries sorted in strictly increasing key order. Bit 15 (`0x8000`) marks a
//! critical key: unknown critical keys are rejected, while unknown optional keys
//! are skipped without requiring a new major version.
//!
//! Defined critical keys in version 1:
//!
//! - `0x8001`: payload byte order (`u8`: `0` = little-endian, `1` = big-endian).
//! - `0x8002`: section index — packed 18-byte `(section_type: u16 LE, offset: u64 LE, len: u64 LE)`
//!   entries sorted in strictly increasing `section_type` order.
//! - `0x8004`: greatest constant depth (`u32` LE).
//! - `0x8005`: greatest constant node count (`u32` LE).
//! - `0x8006`: greatest collection length (`u32` LE).
//!
//! # Section Index & Forward Compatibility
//!
//! Each section entry identifies its type, byte offset from the start of the
//! container, and byte length. Bit 15 (`0x8000`) of `section_type` marks a
//! critical section: unknown optional sections are skipped in O(1) without
//! reading their payload, while unknown critical sections are rejected during
//! header parsing before any body allocations. Empty sections are omitted.
//!
//! Optional debug sections:
//!
//! - `0x0001`: debug instructions
//! - `0x0002`: debug function signatures
//! - `0x0003`: debug reverse function lookup
//! - `0x0004`: debug hash-to-identifier table
//! - `0x0005`: debug global descriptions
//! - `0x0006`: debug declared functions
//!
//! Critical execution sections:
//!
//! - `0x8001`: instructions
//! - `0x8002`: function table
//! - `0x8003`: static strings
//! - `0x8004`: static byte strings
//! - `0x8005`: static object key lists
//! - `0x8006`: drop sets
//! - `0x8007`: runtime type information (RTTI)
//! - `0x8008`: named constants
//! - `0x8009`: global initializers
//! - `0x800A`: global reverse lookup table
//!
//! # Endianness & Resource Accounting
//!
//! Multi-byte operands in section payloads use the byte order recorded in key
//! `0x8001`. When loading a container whose byte order differs from the host
//! target, instructions and metadata are translated once during decoding so the
//! virtual machine always executes native-endian bytecode.
//!
//! Section bounds, critical flags, and high-water marks are checked against
//! caller-supplied [`UnitLimits`] before allocating body buffers, and all body
//! invariants are validated independently of the header.

use core::mem::size_of;

use crate::alloc::{Box, Vec};
use crate::runtime::{DebugInfo, Inst};

use super::codec::{
    ByteReader, ByteWriter, Decode, Decoder, Encode, Encoder, Endian, EndianReader, FixedDecode,
    FixedEncode, HighWaterMarks, MemoryBudget, ReadBytes, UnitFormatError, UnitLimits, WriteBytes,
};
use super::{Instructions, Logic, Unit};

const MAGIC: &[u8; 8] = b"RUNEUNIT";
const MAJOR_VERSION: u32 = 1;
const PREAMBLE_LEN: usize = 16;

const KEY_CRITICAL_MASK: u16 = 0x8000;
const KEY_ENDIAN: u16 = 0x8001;
const KEY_SECTIONS: u16 = 0x8002;
const KEY_MAX_CONST_DEPTH: u16 = 0x8004;
const KEY_MAX_CONST_NODES: u16 = 0x8005;
const KEY_MAX_ITEMS: u16 = 0x8006;

const SECTION_CRITICAL_MASK: u16 = 0x8000;
const SECTION_ENTRY_LEN: usize = 18;
const MAX_ENCODED_SECTIONS: usize = 16;

const SECTION_DEBUG_INSTRUCTIONS: u16 = 0x0001;
const SECTION_DEBUG_FUNCTIONS: u16 = 0x0002;
const SECTION_DEBUG_FUNCTIONS_REV: u16 = 0x0003;
const SECTION_DEBUG_HASH_TO_IDENT: u16 = 0x0004;
const SECTION_DEBUG_GLOBALS: u16 = 0x0005;
const SECTION_DEBUG_DECLARED: u16 = 0x0006;

const SECTION_INSTRUCTIONS: u16 = 0x8001;
const SECTION_FUNCTIONS: u16 = 0x8002;
const SECTION_STATIC_STRINGS: u16 = 0x8003;
const SECTION_STATIC_BYTES: u16 = 0x8004;
const SECTION_STATIC_OBJECT_KEYS: u16 = 0x8005;
const SECTION_DROP_SETS: u16 = 0x8006;
const SECTION_RTTI: u16 = 0x8007;
const SECTION_CONSTANTS: u16 = 0x8008;
const SECTION_GLOBALS: u16 = 0x8009;
const SECTION_GLOBALS_REV: u16 = 0x800A;

#[derive(Default)]
struct SectionList {
    entries: [(u16, usize); MAX_ENCODED_SECTIONS],
    len: usize,
}

impl SectionList {
    fn push(&mut self, section_type: u16, byte_len: usize) -> Result<(), UnitFormatError> {
        let slot = self
            .entries
            .get_mut(self.len)
            .ok_or_else(|| UnitFormatError::limit("too many encoded sections"))?;
        *slot = (section_type, byte_len);
        self.len = self
            .len
            .checked_add(1)
            .ok_or_else(|| UnitFormatError::limit("section count overflow"))?;
        Ok(())
    }

    fn as_slice(&self) -> &[(u16, usize)] {
        self.entries.get(..self.len).unwrap_or(&[])
    }
}

#[derive(Default)]
struct SectionSlices<'a> {
    debug_instructions: Option<&'a [u8]>,
    debug_functions: Option<&'a [u8]>,
    debug_functions_rev: Option<&'a [u8]>,
    debug_hash_to_ident: Option<&'a [u8]>,
    debug_globals: Option<&'a [u8]>,
    debug_declared: Option<&'a [u8]>,
    instructions: Option<&'a [u8]>,
    functions: Option<&'a [u8]>,
    static_strings: Option<&'a [u8]>,
    static_bytes: Option<&'a [u8]>,
    static_object_keys: Option<&'a [u8]>,
    drop_sets: Option<&'a [u8]>,
    rtti: Option<&'a [u8]>,
    constants: Option<&'a [u8]>,
    globals: Option<&'a [u8]>,
    globals_rev: Option<&'a [u8]>,
}

impl<'a> SectionSlices<'a> {
    fn has_debug(&self) -> bool {
        self.debug_instructions.is_some()
            || self.debug_functions.is_some()
            || self.debug_functions_rev.is_some()
            || self.debug_hash_to_ident.is_some()
            || self.debug_globals.is_some()
            || self.debug_declared.is_some()
    }
}

struct ParsedHeader<'a> {
    endian: Endian,
    marks: HighWaterMarks,
    sections: SectionSlices<'a>,
}

fn header_byte_len(section_count: usize) -> Result<usize, UnitFormatError> {
    // Each TLV entry has a 2-byte key and a 2-byte length prefix.
    const ENTRY_OVERHEAD: usize = 4;

    let sections_len = section_count
        .checked_mul(SECTION_ENTRY_LEN)
        .ok_or_else(|| UnitFormatError::limit("section index length overflow"))?;

    let fixed = (ENTRY_OVERHEAD + 1) // KEY_ENDIAN
        + (ENTRY_OVERHEAD + 4) // KEY_MAX_CONST_DEPTH
        + (ENTRY_OVERHEAD + 4) // KEY_MAX_CONST_NODES
        + (ENTRY_OVERHEAD + 4); // KEY_MAX_ITEMS

    fixed
        .checked_add(ENTRY_OVERHEAD)
        .and_then(|n| n.checked_add(sections_len))
        .ok_or_else(|| UnitFormatError::limit("header length overflow"))
}

fn write_tlv(writer: &mut impl WriteBytes, key: u16, value: &[u8]) -> Result<(), UnitFormatError> {
    let len = u16::try_from(value.len())
        .map_err(|_| UnitFormatError::limit("header entry value exceeds u16"))?;
    key.encode_fixed(writer)?;
    len.encode_fixed(writer)?;
    writer.write_bytes(value)
}

fn write_section_index(
    writer: &mut impl WriteBytes,
    sections: &[(u16, usize)],
    body_start: usize,
) -> Result<(), UnitFormatError> {
    let index_len = sections
        .len()
        .checked_mul(SECTION_ENTRY_LEN)
        .ok_or_else(|| UnitFormatError::limit("section index length overflow"))?;
    let index_len_u16 = u16::try_from(index_len)
        .map_err(|_| UnitFormatError::limit("section index exceeds u16"))?;

    KEY_SECTIONS.encode_fixed(writer)?;
    index_len_u16.encode_fixed(writer)?;

    let mut offset = body_start;

    for &(section_type, len) in sections {
        let offset_u64 = u64::try_from(offset)
            .map_err(|_| UnitFormatError::limit("section offset exceeds u64"))?;
        let len_u64 =
            u64::try_from(len).map_err(|_| UnitFormatError::limit("section length exceeds u64"))?;

        section_type.encode_fixed(writer)?;
        offset_u64.encode_fixed(writer)?;
        len_u64.encode_fixed(writer)?;

        offset = offset
            .checked_add(len)
            .ok_or_else(|| UnitFormatError::limit("section offset overflow"))?;
    }

    Ok(())
}

fn measure_section<T>(
    encoder: &mut Encoder<'_>,
    sections: &mut SectionList,
    section_type: u16,
    value: &T,
) -> Result<(), UnitFormatError>
where
    T: Encode,
{
    let start = encoder.len();
    value.encode(encoder)?;
    let len = encoder
        .len()
        .checked_sub(start)
        .ok_or_else(|| UnitFormatError::invalid("invalid section byte length"))?;
    sections.push(section_type, len)
}

fn decode_section<T>(
    bytes: &[u8],
    endian: Endian,
    limits: &UnitLimits,
    budget: &mut MemoryBudget,
) -> Result<T, UnitFormatError>
where
    T: Decode,
{
    let mut decoder = Decoder::new(bytes, endian, limits, budget);
    let value = T::decode(&mut decoder)?;

    if !decoder.is_empty() {
        return Err(UnitFormatError::invalid("trailing bytes in section"));
    }

    Ok(value)
}

fn parse_sections<'a>(
    bytes: &'a [u8],
    body_start: usize,
    raw: &[u8],
    include_debug: bool,
) -> Result<SectionSlices<'a>, UnitFormatError> {
    if !raw.len().is_multiple_of(SECTION_ENTRY_LEN) {
        return Err(UnitFormatError::invalid(
            "section index length is not a multiple of entry size",
        ));
    }

    let body_len = bytes
        .len()
        .checked_sub(body_start)
        .ok_or_else(UnitFormatError::truncated)?;
    let mut reader = EndianReader::new(raw, Endian::Little);
    let mut prev_type: Option<u16> = None;
    let mut total_bytes = 0usize;
    let mut max_end = body_start;
    let mut slices = SectionSlices::default();

    while !reader.is_empty() {
        let section_type = u16::decode_fixed(&mut reader)?;

        if let Some(prev) = prev_type {
            if prev >= section_type {
                return Err(UnitFormatError::invalid(
                    "section types must be strictly increasing",
                ));
            }
        }

        prev_type = Some(section_type);

        let offset = usize::try_from(u64::decode_fixed(&mut reader)?)
            .map_err(|_| UnitFormatError::limit("section offset exceeds platform usize"))?;
        let len = usize::try_from(u64::decode_fixed(&mut reader)?)
            .map_err(|_| UnitFormatError::limit("section length exceeds platform usize"))?;

        if offset < body_start {
            return Err(UnitFormatError::invalid(
                "section offset points inside preamble or header",
            ));
        }

        let end = offset
            .checked_add(len)
            .ok_or_else(|| UnitFormatError::limit("section end overflow"))?;

        if end > bytes.len() {
            return Err(UnitFormatError::truncated());
        }

        total_bytes = total_bytes
            .checked_add(len)
            .ok_or_else(|| UnitFormatError::limit("total section size overflow"))?;

        if total_bytes > body_len {
            return Err(UnitFormatError::invalid("overlapping section ranges"));
        }

        if end > max_end {
            max_end = end;
        }

        match section_type {
            SECTION_DEBUG_INSTRUCTIONS
            | SECTION_DEBUG_FUNCTIONS
            | SECTION_DEBUG_FUNCTIONS_REV
            | SECTION_DEBUG_HASH_TO_IDENT
            | SECTION_DEBUG_GLOBALS
            | SECTION_DEBUG_DECLARED => {
                if !include_debug {
                    continue;
                }

                let slice = bytes
                    .get(offset..end)
                    .ok_or_else(UnitFormatError::truncated)?;

                match section_type {
                    SECTION_DEBUG_INSTRUCTIONS => slices.debug_instructions = Some(slice),
                    SECTION_DEBUG_FUNCTIONS => slices.debug_functions = Some(slice),
                    SECTION_DEBUG_FUNCTIONS_REV => slices.debug_functions_rev = Some(slice),
                    SECTION_DEBUG_HASH_TO_IDENT => slices.debug_hash_to_ident = Some(slice),
                    SECTION_DEBUG_GLOBALS => slices.debug_globals = Some(slice),
                    SECTION_DEBUG_DECLARED => slices.debug_declared = Some(slice),
                    _ => {}
                }
            }
            SECTION_INSTRUCTIONS => {
                slices.instructions = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_FUNCTIONS => {
                slices.functions = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_STATIC_STRINGS => {
                slices.static_strings = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_STATIC_BYTES => {
                slices.static_bytes = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_STATIC_OBJECT_KEYS => {
                slices.static_object_keys = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_DROP_SETS => {
                slices.drop_sets = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_RTTI => {
                slices.rtti = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_CONSTANTS => {
                slices.constants = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_GLOBALS => {
                slices.globals = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            SECTION_GLOBALS_REV => {
                slices.globals_rev = Some(
                    bytes
                        .get(offset..end)
                        .ok_or_else(UnitFormatError::truncated)?,
                );
            }
            _ if section_type & SECTION_CRITICAL_MASK != 0 => {
                return Err(UnitFormatError::invalid("unknown critical section"));
            }
            _ => {
                // Unknown optional sections are skipped via the header index
                // without reading their payload.
            }
        }
    }

    if max_end != bytes.len() {
        return Err(UnitFormatError::invalid("trailing bytes in container"));
    }

    Ok(slices)
}

fn parse_header<'a>(
    bytes: &'a [u8],
    limits: &UnitLimits,
) -> Result<ParsedHeader<'a>, UnitFormatError> {
    let mut preamble = EndianReader::new(bytes, Endian::Little);

    if preamble.read_bytes(MAGIC.len())? != MAGIC {
        return Err(UnitFormatError::invalid("bad unit magic"));
    }

    if u32::decode_fixed(&mut preamble)? != MAJOR_VERSION {
        return Err(UnitFormatError::invalid("unsupported unit version"));
    }

    let header_len = u32::decode_fixed(&mut preamble)?;
    let header_len = usize::try_from(header_len)
        .map_err(|_| UnitFormatError::limit("header length exceeds platform usize"))?;
    let body_start = PREAMBLE_LEN
        .checked_add(header_len)
        .ok_or_else(|| UnitFormatError::limit("header end overflow"))?;
    let header_bytes = preamble.read_bytes(header_len)?;

    let mut header = EndianReader::new(header_bytes, Endian::Little);
    let mut prev_key: Option<u16> = None;
    let mut endian: Option<Endian> = None;
    let mut sections: Option<SectionSlices<'a>> = None;
    let mut max_depth: Option<usize> = None;
    let mut max_nodes: Option<usize> = None;
    let mut max_items: Option<usize> = None;

    while !header.is_empty() {
        let key = u16::decode_fixed(&mut header)?;

        if let Some(prev) = prev_key {
            if prev >= key {
                return Err(UnitFormatError::invalid(
                    "header keys must be strictly increasing",
                ));
            }
        }

        prev_key = Some(key);

        let value_len = usize::from(u16::decode_fixed(&mut header)?);
        let value = header.read_bytes(value_len)?;
        let mut field = EndianReader::new(value, Endian::Little);

        match key {
            KEY_ENDIAN => {
                let raw = u8::decode_fixed(&mut field)?;
                endian = Some(
                    Endian::from_u8(raw)
                        .ok_or_else(|| UnitFormatError::invalid("invalid endianness value"))?,
                );
            }
            KEY_SECTIONS => {
                sections = Some(parse_sections(bytes, body_start, value, limits.debug)?);
                continue;
            }
            KEY_MAX_CONST_DEPTH => {
                max_depth = Some(usize::decode_fixed(&mut field)?);
            }
            KEY_MAX_CONST_NODES => {
                max_nodes = Some(usize::decode_fixed(&mut field)?);
            }
            KEY_MAX_ITEMS => {
                max_items = Some(usize::decode_fixed(&mut field)?);
            }
            _ if key & KEY_CRITICAL_MASK != 0 => {
                return Err(UnitFormatError::invalid("unknown critical header key"));
            }
            _ => {
                // Unknown optional entries are ignored so new metadata can be
                // added without changing the major version.
                continue;
            }
        }

        if !field.is_empty() {
            return Err(UnitFormatError::invalid("trailing bytes in header value"));
        }
    }

    let endian = endian.ok_or_else(|| UnitFormatError::invalid("missing endianness header"))?;
    let sections =
        sections.ok_or_else(|| UnitFormatError::invalid("missing section index header"))?;
    let marks = HighWaterMarks {
        max_depth: max_depth
            .ok_or_else(|| UnitFormatError::invalid("missing max const depth header"))?,
        max_nodes: max_nodes
            .ok_or_else(|| UnitFormatError::invalid("missing max const nodes header"))?,
        max_items: max_items.ok_or_else(|| UnitFormatError::invalid("missing max items header"))?,
    };

    if marks.max_depth > limits.constants.max_depth
        || marks.max_nodes > limits.constants.max_nodes
        || marks.max_items > limits.max_items
    {
        return Err(UnitFormatError::limit(
            "unit header exceeds configured limits",
        ));
    }

    Ok(ParsedHeader {
        endian,
        marks,
        sections,
    })
}

impl Unit {
    /// Encode a deterministic unit container in native byte order within the
    /// supplied limits.
    pub fn encode(&self, limits: &UnitLimits) -> Result<Vec<u8>, UnitFormatError> {
        self.encode_with_endian(limits, Endian::NATIVE)
    }

    /// Encode a deterministic unit container using the specified payload byte
    /// order within the supplied limits.
    pub fn encode_with_endian(
        &self,
        limits: &UnitLimits,
        endian: Endian,
    ) -> Result<Vec<u8>, UnitFormatError> {
        let mut budget = MemoryBudget::new(limits.max_memory);
        self.validate(limits, &mut budget, limits.debug)?;

        let mut sections = SectionList::default();
        let mut measure = Encoder::measuring(endian, limits, &mut budget);

        if limits.debug {
            if let Some(debug) = &self.debug {
                if !debug.instructions.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_INSTRUCTIONS,
                        &debug.instructions,
                    )?;
                }

                if !debug.functions.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_FUNCTIONS,
                        &debug.functions,
                    )?;
                }

                if !debug.functions_rev.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_FUNCTIONS_REV,
                        &debug.functions_rev,
                    )?;
                }

                if !debug.hash_to_ident.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_HASH_TO_IDENT,
                        &debug.hash_to_ident,
                    )?;
                }

                if !debug.globals.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_GLOBALS,
                        &debug.globals,
                    )?;
                }

                if !debug.declared.is_empty() {
                    measure_section(
                        &mut measure,
                        &mut sections,
                        SECTION_DEBUG_DECLARED,
                        &debug.declared,
                    )?;
                }
            }
        }

        let logic = &self.logic;

        if logic.storage.len() != 0 {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_INSTRUCTIONS,
                &logic.storage,
            )?;
        }

        if !logic.functions.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_FUNCTIONS,
                &logic.functions,
            )?;
        }

        if !logic.static_strings.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_STATIC_STRINGS,
                &logic.static_strings,
            )?;
        }

        if !logic.static_bytes.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_STATIC_BYTES,
                &logic.static_bytes,
            )?;
        }

        if !logic.static_object_keys.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_STATIC_OBJECT_KEYS,
                &logic.static_object_keys,
            )?;
        }

        if !logic.drop_sets.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_DROP_SETS,
                &logic.drop_sets,
            )?;
        }

        if !logic.rtti.is_empty() {
            measure_section(&mut measure, &mut sections, SECTION_RTTI, &logic.rtti)?;
        }

        if !logic.constants.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_CONSTANTS,
                &logic.constants,
            )?;
        }

        if !logic.globals.is_empty() {
            measure_section(&mut measure, &mut sections, SECTION_GLOBALS, &logic.globals)?;
        }

        if !logic.globals_rev.is_empty() {
            measure_section(
                &mut measure,
                &mut sections,
                SECTION_GLOBALS_REV,
                &logic.globals_rev,
            )?;
        }

        let marks = measure.high_water_marks();
        let body_len = measure.len();
        let header_len = header_byte_len(sections.len)?;
        let body_start = PREAMBLE_LEN
            .checked_add(header_len)
            .ok_or_else(|| UnitFormatError::limit("header end overflow"))?;
        let total = body_start
            .checked_add(body_len)
            .filter(|n| *n <= limits.max_bytes)
            .ok_or_else(|| UnitFormatError::limit("container exceeds max_bytes"))?;

        budget.charge(total)?;

        let mut out = Vec::try_with_capacity(total)?;
        let mut header_writer = Encoder::writing(&mut out, Endian::Little, limits, &mut budget);
        header_writer.write_bytes(MAGIC)?;
        MAJOR_VERSION.encode_fixed(&mut header_writer)?;
        let header_len_u32 = u32::try_from(header_len)
            .map_err(|_| UnitFormatError::limit("header length exceeds u32"))?;
        header_len_u32.encode_fixed(&mut header_writer)?;

        let max_depth_u32 = u32::try_from(marks.max_depth)
            .map_err(|_| UnitFormatError::limit("max constant depth exceeds u32"))?;
        let max_nodes_u32 = u32::try_from(marks.max_nodes)
            .map_err(|_| UnitFormatError::limit("max constant nodes exceeds u32"))?;
        let max_items_u32 = u32::try_from(marks.max_items)
            .map_err(|_| UnitFormatError::limit("max items exceeds u32"))?;

        write_tlv(&mut header_writer, KEY_ENDIAN, &[endian.as_u8()])?;
        write_section_index(&mut header_writer, sections.as_slice(), body_start)?;
        write_tlv(
            &mut header_writer,
            KEY_MAX_CONST_DEPTH,
            &max_depth_u32.to_le_bytes(),
        )?;
        write_tlv(
            &mut header_writer,
            KEY_MAX_CONST_NODES,
            &max_nodes_u32.to_le_bytes(),
        )?;
        write_tlv(
            &mut header_writer,
            KEY_MAX_ITEMS,
            &max_items_u32.to_le_bytes(),
        )?;

        let mut body_writer = Encoder::writing(&mut out, endian, limits, &mut budget);

        for &(section_type, _) in sections.as_slice() {
            match section_type {
                SECTION_DEBUG_INSTRUCTIONS => {
                    if let Some(debug) = &self.debug {
                        debug.instructions.encode(&mut body_writer)?;
                    }
                }
                SECTION_DEBUG_FUNCTIONS => {
                    if let Some(debug) = &self.debug {
                        debug.functions.encode(&mut body_writer)?;
                    }
                }
                SECTION_DEBUG_FUNCTIONS_REV => {
                    if let Some(debug) = &self.debug {
                        debug.functions_rev.encode(&mut body_writer)?;
                    }
                }
                SECTION_DEBUG_HASH_TO_IDENT => {
                    if let Some(debug) = &self.debug {
                        debug.hash_to_ident.encode(&mut body_writer)?;
                    }
                }
                SECTION_DEBUG_GLOBALS => {
                    if let Some(debug) = &self.debug {
                        debug.globals.encode(&mut body_writer)?;
                    }
                }
                SECTION_DEBUG_DECLARED => {
                    if let Some(debug) = &self.debug {
                        debug.declared.encode(&mut body_writer)?;
                    }
                }
                SECTION_INSTRUCTIONS => logic.storage.encode(&mut body_writer)?,
                SECTION_FUNCTIONS => logic.functions.encode(&mut body_writer)?,
                SECTION_STATIC_STRINGS => logic.static_strings.encode(&mut body_writer)?,
                SECTION_STATIC_BYTES => logic.static_bytes.encode(&mut body_writer)?,
                SECTION_STATIC_OBJECT_KEYS => logic.static_object_keys.encode(&mut body_writer)?,
                SECTION_DROP_SETS => logic.drop_sets.encode(&mut body_writer)?,
                SECTION_RTTI => logic.rtti.encode(&mut body_writer)?,
                SECTION_CONSTANTS => logic.constants.encode(&mut body_writer)?,
                SECTION_GLOBALS => logic.globals.encode(&mut body_writer)?,
                SECTION_GLOBALS_REV => logic.globals_rev.encode(&mut body_writer)?,
                _ => {}
            }
        }

        Ok(out)
    }

    /// Decode and validate a unit container without data-dependent stack
    /// recursion. Foreign-endian payloads are translated into native byte order
    /// during loading.
    pub fn decode(bytes: &[u8], limits: &UnitLimits) -> Result<Self, UnitFormatError> {
        if bytes.len() > limits.max_bytes {
            return Err(UnitFormatError::limit("container exceeds max_bytes"));
        }

        let header = parse_header(bytes, limits)?;
        let slices = header.sections;

        let mut body_limits = *limits;
        body_limits.constants.max_depth = header.marks.max_depth;
        body_limits.constants.max_nodes = header.marks.max_nodes;
        body_limits.max_items = header.marks.max_items;

        let mut budget = MemoryBudget::new(limits.max_memory);
        let mut logic = Logic::default();

        if let Some(raw) = slices.instructions {
            logic.storage = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.functions {
            logic.functions = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.static_strings {
            logic.static_strings = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.static_bytes {
            logic.static_bytes = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.static_object_keys {
            logic.static_object_keys =
                decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.drop_sets {
            logic.drop_sets = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.rtti {
            logic.rtti = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.constants {
            logic.constants = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.globals {
            logic.globals = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        if let Some(raw) = slices.globals_rev {
            logic.globals_rev = decode_section(raw, header.endian, &body_limits, &mut budget)?;
        }

        let debug = if limits.debug && slices.has_debug() {
            budget.charge(size_of::<DebugInfo>())?;
            let mut debug = Box::try_new(DebugInfo::default())?;

            if let Some(raw) = slices.debug_instructions {
                debug.instructions = decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            if let Some(raw) = slices.debug_functions {
                debug.functions = decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            if let Some(raw) = slices.debug_functions_rev {
                debug.functions_rev =
                    decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            if let Some(raw) = slices.debug_hash_to_ident {
                debug.hash_to_ident =
                    decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            if let Some(raw) = slices.debug_globals {
                debug.globals = decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            if let Some(raw) = slices.debug_declared {
                debug.declared = decode_section(raw, header.endian, &body_limits, &mut budget)?;
            }

            Some(debug)
        } else {
            None
        };

        let unit = Self { logic, debug };
        unit.validate(limits, &mut budget, unit.debug.is_some())?;
        Ok(unit)
    }
}

impl Encode for Instructions {
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), UnitFormatError> {
        encoder.write_count(self.len())?;
        encoder.write_count(self.as_bytes().len())?;

        if encoder.endian() == Endian::NATIVE || encoder.is_measuring() {
            return encoder.write_bytes(self.as_bytes());
        }

        let mut reader = ByteReader::new(self.as_bytes());

        while !reader.is_empty() {
            let inst = Inst::decode_from(&mut reader)?;
            inst.encode_into(encoder)?;
        }

        Ok(())
    }
}

impl Decode for Instructions {
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, UnitFormatError> {
        let count = decoder.read_count()?;
        let byte_len = decoder.read_count()?;

        decoder.charge_array::<u8>(byte_len)?;
        decoder.charge_array::<u32>(count)?;

        let raw = decoder.read_bytes(byte_len)?;
        let mut offsets = Vec::try_with_capacity(count)?;

        if decoder.endian() == Endian::NATIVE {
            let mut cursor = ByteReader::new(raw);

            for _ in 0..count {
                let offset = raw
                    .len()
                    .checked_sub(cursor.remaining())
                    .ok_or_else(|| UnitFormatError::invalid("instruction offset underflow"))?;
                let offset = u32::try_from(offset)
                    .map_err(|_| UnitFormatError::limit("instruction offset exceeds u32"))?;
                offsets.try_push(offset)?;
                Inst::decode_from(&mut cursor)?;
            }

            if !cursor.is_empty() {
                return Err(UnitFormatError::invalid(
                    "trailing bytes in instruction stream",
                ));
            }

            let bytes = Vec::try_from(raw)?;
            Ok(Self::from_parts(bytes, offsets))
        } else {
            let mut cursor = EndianReader::new(raw, decoder.endian());
            let mut bytes = Vec::try_with_capacity(byte_len)?;
            let mut writer = ByteWriter::new(&mut bytes);

            for _ in 0..count {
                let offset = u32::try_from(writer.len())
                    .map_err(|_| UnitFormatError::limit("instruction offset exceeds u32"))?;
                offsets.try_push(offset)?;
                let inst = Inst::decode_from(&mut cursor)?;
                inst.encode_into(&mut writer)?;
            }

            if !cursor.is_empty() {
                return Err(UnitFormatError::invalid(
                    "trailing bytes in instruction stream",
                ));
            }

            Ok(Self::from_parts(bytes, offsets))
        }
    }
}
