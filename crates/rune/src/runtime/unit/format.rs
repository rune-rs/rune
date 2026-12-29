//! Version 1 unit container format.
//!
//! A container consists of a portable 16-byte little-endian preamble, an
//! extensible key-value header, an execution section, and an optional debug
//! section.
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
//! - `0x8002`: execution section byte length (`u64` LE).
//! - `0x8003`: debug section byte length (`u64` LE, present iff non-zero).
//! - `0x8004`: greatest constant depth (`u32` LE).
//! - `0x8005`: greatest constant node count (`u32` LE).
//! - `0x8006`: greatest collection length (`u32` LE).
//!
//! # Endianness & Resource Accounting
//!
//! Multi-byte operands in the execution and debug sections use the byte order
//! recorded in key `0x8001`. When loading a container whose byte order differs
//! from the host target, instructions and metadata are translated once during
//! decoding so the virtual machine always executes native-endian bytecode.
//!
//! High-water marks are checked against caller-supplied [`UnitLimits`] before
//! allocating body buffers, and all body invariants are validated independently
//! of the header.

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
const KEY_LOGIC_LEN: u16 = 0x8002;
const KEY_DEBUG_LEN: u16 = 0x8003;
const KEY_MAX_CONST_DEPTH: u16 = 0x8004;
const KEY_MAX_CONST_NODES: u16 = 0x8005;
const KEY_MAX_ITEMS: u16 = 0x8006;

#[derive(Debug, Clone, Copy)]
struct ParsedHeader {
    endian: Endian,
    debug_len: usize,
    marks: HighWaterMarks,
}

fn header_byte_len(debug_len: usize) -> usize {
    // Each TLV entry has a 2-byte key and a 2-byte length prefix.
    const ENTRY_OVERHEAD: usize = 4;

    let base = (ENTRY_OVERHEAD + 1) // KEY_ENDIAN
        + (ENTRY_OVERHEAD + 8) // KEY_LOGIC_LEN
        + (ENTRY_OVERHEAD + 4) // KEY_MAX_CONST_DEPTH
        + (ENTRY_OVERHEAD + 4) // KEY_MAX_CONST_NODES
        + (ENTRY_OVERHEAD + 4); // KEY_MAX_ITEMS

    if debug_len != 0 {
        base + (ENTRY_OVERHEAD + 8) // KEY_DEBUG_LEN
    } else {
        base
    }
}

fn write_tlv(writer: &mut impl WriteBytes, key: u16, value: &[u8]) -> Result<(), UnitFormatError> {
    let len = u16::try_from(value.len())
        .map_err(|_| UnitFormatError::limit("header entry value exceeds u16"))?;
    key.encode_fixed(writer)?;
    len.encode_fixed(writer)?;
    writer.write_bytes(value)
}

fn parse_header<'a>(
    bytes: &'a [u8],
    limits: &UnitLimits,
) -> Result<(ParsedHeader, &'a [u8], &'a [u8]), UnitFormatError> {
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
    let header_bytes = preamble.read_bytes(header_len)?;

    let mut header = EndianReader::new(header_bytes, Endian::Little);
    let mut prev_key: Option<u16> = None;
    let mut endian: Option<Endian> = None;
    let mut logic_len: Option<usize> = None;
    let mut debug_len: Option<usize> = None;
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
            KEY_LOGIC_LEN => {
                let raw = u64::decode_fixed(&mut field)?;
                logic_len = Some(
                    usize::try_from(raw)
                        .map_err(|_| UnitFormatError::limit("logic section length overflow"))?,
                );
            }
            KEY_DEBUG_LEN => {
                let raw = u64::decode_fixed(&mut field)?;

                if raw == 0 {
                    return Err(UnitFormatError::invalid("empty debug section entry"));
                }

                debug_len = Some(
                    usize::try_from(raw)
                        .map_err(|_| UnitFormatError::limit("debug section length overflow"))?,
                );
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
    let logic_len =
        logic_len.ok_or_else(|| UnitFormatError::invalid("missing logic length header"))?;
    let debug_len = debug_len.unwrap_or(0);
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

    if logic_len.checked_add(debug_len) != Some(preamble.remaining()) {
        return Err(UnitFormatError::invalid(
            "section lengths do not match container size",
        ));
    }

    let logic_bytes = preamble.read_bytes(logic_len)?;
    let debug_bytes = preamble.read_bytes(debug_len)?;

    Ok((
        ParsedHeader {
            endian,
            debug_len,
            marks,
        },
        logic_bytes,
        debug_bytes,
    ))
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

        let mut measure = Encoder::measuring(endian, limits, &mut budget);
        self.logic.encode(&mut measure)?;
        let logic_len = measure.len();

        if limits.debug {
            if let Some(debug) = &self.debug {
                debug.encode(&mut measure)?;
            }
        }

        let debug_len = measure
            .len()
            .checked_sub(logic_len)
            .ok_or_else(|| UnitFormatError::invalid("invalid debug section length"))?;
        let marks = measure.high_water_marks();
        let header_len = header_byte_len(debug_len);
        let total = PREAMBLE_LEN
            .checked_add(header_len)
            .and_then(|n| n.checked_add(measure.len()))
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

        let logic_len_u64 = u64::try_from(logic_len)
            .map_err(|_| UnitFormatError::limit("logic section length exceeds u64"))?;
        let max_depth_u32 = u32::try_from(marks.max_depth)
            .map_err(|_| UnitFormatError::limit("max constant depth exceeds u32"))?;
        let max_nodes_u32 = u32::try_from(marks.max_nodes)
            .map_err(|_| UnitFormatError::limit("max constant nodes exceeds u32"))?;
        let max_items_u32 = u32::try_from(marks.max_items)
            .map_err(|_| UnitFormatError::limit("max items exceeds u32"))?;

        write_tlv(&mut header_writer, KEY_ENDIAN, &[endian.as_u8()])?;
        write_tlv(
            &mut header_writer,
            KEY_LOGIC_LEN,
            &logic_len_u64.to_le_bytes(),
        )?;

        if debug_len != 0 {
            let debug_len_u64 = u64::try_from(debug_len)
                .map_err(|_| UnitFormatError::limit("debug section length exceeds u64"))?;
            write_tlv(
                &mut header_writer,
                KEY_DEBUG_LEN,
                &debug_len_u64.to_le_bytes(),
            )?;
        }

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
        self.logic.encode(&mut body_writer)?;

        if limits.debug {
            if let Some(debug) = &self.debug {
                debug.encode(&mut body_writer)?;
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

        let (header, logic_bytes, debug_bytes) = parse_header(bytes, limits)?;

        let mut body_limits = *limits;
        body_limits.constants.max_depth = header.marks.max_depth;
        body_limits.constants.max_nodes = header.marks.max_nodes;
        body_limits.max_items = header.marks.max_items;

        let mut budget = MemoryBudget::new(limits.max_memory);
        let mut logic_decoder = Decoder::new(logic_bytes, header.endian, &body_limits, &mut budget);
        let logic = Logic::decode(&mut logic_decoder)?;

        if !logic_decoder.is_empty() {
            return Err(UnitFormatError::invalid(
                "trailing bytes in execution section",
            ));
        }

        let debug = if limits.debug && header.debug_len != 0 {
            let mut debug_decoder =
                Decoder::new(debug_bytes, header.endian, &body_limits, &mut budget);
            let debug = Box::<DebugInfo>::decode(&mut debug_decoder)?;

            if !debug_decoder.is_empty() {
                return Err(UnitFormatError::invalid("trailing bytes in debug section"));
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
