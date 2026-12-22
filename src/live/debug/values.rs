//! Turns the bytes of variables into what a person would write in the sketch.
use super::{
    Variable,
    stack::{Finder, Frame, Place},
    symbols::{self, At, Entry, Symbols},
};
use gimli::{AttributeValue, DwAt, DwTag, Range, constants::*};
use siflux_avr::{Avr, Instruction};

/// Elements of an array that are listed one by one.
const ELEMENTS: usize = 256;
/// Characters of a text or of a summary.
const TEXT: usize = 80;
/// Pointers that are followed from a variable, which stops at linked lists.
const LINKS: usize = 2;
/// Entries of one snapshot in all, so that no sketch can make it slow.
const ENTRIES: usize = 20_000;

/// Reads variables of a stopped program.
pub(super) struct Values<'v, 'a> {
    symbols: &'v Symbols<'a>,
    avr: &'v Avr,
    left: usize,
}

fn unsigned(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte))
}

/// The number in the lowest `bits` bits.
fn number(value: u64, bits: u32, signed: bool) -> i128 {
    let unused = 64 - bits.clamp(1, 64);
    if signed { ((value << unused) as i64 >> unused).into() } else { (value << unused >> unused).into() }
}

fn shorten(text: String) -> String {
    match text.char_indices().nth(TEXT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// Beyond the 32 registers in a mask of written ones: a larger number replaced the variable.
const LOST: u64 = 1 << 32;

/// Whether an instruction that writes a register puts the upper part of a larger number there.
fn is_upper_part(before: Option<Instruction>, i: &Instruction, register: u32) -> bool {
    let Some(below) = register.checked_sub(1) else { return false };
    let word = i.word;
    // SBC, ADC and SBCI go on with the carry of the register below.
    let carries = matches!(word >> 10, 0b10 | 0b111) || word >> 12 == 0b100;
    // LDI, MOV, IN, all loads, POP and clearing with EOR do not depend on the old value.
    let replaces = matches!(word >> 12, 0b1110 | 0b1001 | 0b1000 | 0b1010 | 0b1011)
        || word >> 10 == 0b1011
        || word >> 10 == 0b1001 && (word >> 5 & 16 | word & 15) == word >> 4 & 31;
    carries || i.writes >> below & 1 != 0 || replaces && before.is_some_and(|b| b.writes == 1 << below)
}

/// The registers that a call may leave with something else in them: r0, r18 to r27, r30 and r31.
const CALL_USED: u32 = 0xcffc_0001;

/// Whether this is CALL, RCALL, ICALL or EICALL.
fn is_call(i: &Instruction) -> bool {
    i.word & 0xfe0e == 0x940e || i.word >> 12 == 0b1101 || matches!(i.word, 0x9509 | 0x9519)
}

impl<'v, 'a> Values<'v, 'a> {
    pub fn new(symbols: &'v Symbols<'a>, avr: &'v Avr) -> Self {
        Self { symbols, avr, left: ENTRIES }
    }

    fn entry(&self, at: At) -> Option<Entry<'v, 'a>> {
        self.symbols.units[at.0].entry(at.1).ok()
    }

    fn attribute(&self, at: At, name: DwAt) -> Option<AttributeValue<symbols::Reader<'a>>> {
        self.symbols.attribute(at, name).map(|(_, value)| value)
    }

    fn size(&self, at: At, name: DwAt) -> Option<usize> {
        self.attribute(at, name)?.udata_value()?.try_into().ok()
    }

    /// The type that an entry refers to.
    fn target(&self, at: At) -> Option<At> {
        let (unit, value) = self.symbols.attribute(at, DW_AT_type)?;
        self.symbols.follow(unit, value)
    }

    /// The entry behind names and qualifiers, with its tag.
    fn bare(&self, mut at: At) -> Option<(At, DwTag)> {
        for _ in 0..16 {
            match self.entry(at)?.tag() {
                DW_TAG_typedef | DW_TAG_const_type | DW_TAG_volatile_type | DW_TAG_restrict_type => {
                    at = self.target(at)?;
                }
                tag => return Some((at, tag)),
            }
        }
        None
    }

    fn name(&self, at: At) -> Option<String> {
        self.symbols.text(at.0, self.attribute(at, DW_AT_name)?)
    }

    fn children(&self, at: At) -> Vec<(At, DwTag)> {
        let mut found = vec![];
        let unit = &self.symbols.units[at.0];
        if let Ok(mut tree) = unit.entries_tree(Some(at.1))
            && let Ok(root) = tree.root()
        {
            let mut children = root.children();
            while let Ok(Some(child)) = children.next() {
                found.push(((at.0, child.entry().offset()), child.entry().tag()));
            }
        }
        found
    }

    /// The type as in the source, without qualifiers.
    fn type_name(&self, at: Option<At>, depth: usize) -> String {
        let Some(at) = at else { return "void".into() };
        let Some(entry) = self.entry(at).filter(|_| depth < 16) else { return "?".into() };
        let inner = || self.type_name(self.target(at), depth + 1);
        match entry.tag() {
            DW_TAG_const_type | DW_TAG_volatile_type | DW_TAG_restrict_type => inner(),
            DW_TAG_pointer_type => format!("{}*", inner()),
            DW_TAG_reference_type | DW_TAG_rvalue_reference_type => format!("{}&", inner()),
            DW_TAG_array_type => {
                let sizes: String = self.lengths(at).iter().map(|n| format!("[{n}]")).collect();
                format!("{}{sizes}", inner())
            }
            DW_TAG_subroutine_type => "function".into(),
            // The compiler spells these out.
            DW_TAG_base_type => match self.name(at).unwrap_or_default().as_str() {
                "long int" => "long".into(),
                "long unsigned int" => "unsigned long".into(),
                "long long int" => "long long".into(),
                "long long unsigned int" => "unsigned long long".into(),
                "short int" => "short".into(),
                "short unsigned int" => "unsigned short".into(),
                name => name.into(),
            },
            _ => self.name(at).unwrap_or_else(|| "?".into()),
        }
    }

    /// The length of every dimension of an array.
    fn lengths(&self, array: At) -> Vec<usize> {
        let ranges = self.children(array).into_iter().filter(|(_, tag)| *tag == DW_TAG_subrange_type);
        ranges
            .map(|(at, _)| {
                let last = self.size(at, DW_AT_upper_bound).filter(|&n| n < 1 << 16);
                self.size(at, DW_AT_count).or(last.map(|n| n + 1)).unwrap_or(0)
            })
            .collect()
    }

    fn size_of(&self, at: At) -> Option<usize> {
        let (at, tag) = self.bare(at)?;
        if tag == DW_TAG_array_type {
            return self.lengths(at).iter().try_fold(self.size_of(self.target(at)?)?, |n, &m| n.checked_mul(m));
        }
        self.size(at, DW_AT_byte_size).filter(|&n| n < 1 << 16)
    }

    /// A line of text in memory that ends with a zero byte.
    fn text(&self, place: &Place, longest: usize) -> Option<String> {
        let mut bytes = vec![];
        while bytes.len() < longest {
            match place.read(self.avr, bytes.len(), 1)?[0] {
                0 => break,
                byte => bytes.push(byte),
            }
        }
        Some(format!("\"{}\"", shorten(String::from_utf8_lossy(&bytes).escape_debug().collect())))
    }

    fn character(byte: u8) -> String {
        match byte {
            0 => "'\\0'".into(),
            b' '..=b'~' => format!("'{}' {byte}", char::from(byte).escape_debug()),
            _ => (byte as i8).to_string(),
        }
    }

    fn base(&self, at: At, bytes: &[u8], bits: Option<u32>) -> Option<String> {
        let AttributeValue::Encoding(encoding) = self.attribute(at, DW_AT_encoding)? else { return None };
        let value = unsigned(bytes);
        let bits = bits.unwrap_or(8 * bytes.len() as u32);
        Some(match (encoding, bytes) {
            (DW_ATE_float, &[a, b, c, d]) => format!("{:?}", f32::from_le_bytes([a, b, c, d])),
            (DW_ATE_boolean, _) if value < 2 => (value == 1).to_string(),
            (DW_ATE_signed_char | DW_ATE_unsigned_char, &[byte]) if self.name(at).as_deref() == Some("char") => {
                Self::character(byte)
            }
            _ => {
                let signed = [DW_ATE_signed, DW_ATE_signed_char].contains(&encoding);
                number(value, bits, signed).to_string()
            }
        })
    }

    fn constant(&self, enumeration: At, bytes: &[u8]) -> String {
        let bits = 8 * bytes.len() as u32;
        let wanted = number(unsigned(bytes), bits, false);
        let value = |at| match self.attribute(at, DW_AT_const_value)? {
            AttributeValue::Udata(n) => Some(i128::from(n)),
            value => Some(number(value.sdata_value()? as u64, bits, false)),
        };
        let mut names = self.children(enumeration).into_iter().filter(|(_, tag)| *tag == DW_TAG_enumerator);
        let found = names.find(|&(at, _)| value(at) == Some(wanted)).and_then(|(at, _)| self.name(at));
        found.unwrap_or_else(|| wanted.to_string())
    }

    fn pointer(&mut self, at: At, bytes: &[u8], links: usize) -> (String, Vec<Variable>) {
        let address = unsigned(bytes) as u16;
        if address == 0 {
            return ("null".into(), vec![]);
        }
        let plain = format!("0x{address:04x}");
        let Some(target) = self.target(at) else { return (plain, vec![]) };
        let Some((bare, tag)) = self.bare(target) else { return (plain, vec![]) };
        let place = Place::Ram(address);
        match tag {
            DW_TAG_subroutine_type => {
                let to = 2 * u32::from(address);
                let name = self.symbols.functions.iter().find(|f| f.start == to).map(|f| f.name.clone());
                (name.unwrap_or(plain), vec![])
            }
            DW_TAG_base_type if self.name(bare).as_deref() == Some("char") => {
                (self.text(&place, 1024).unwrap_or(plain), vec![])
            }
            // The type behind F("text"), which is only declared.
            _ if self.name(bare).as_deref() == Some("__FlashStringHelper") => {
                (self.text(&Place::Flash(address.into()), 1024).unwrap_or(plain), vec![])
            }
            DW_TAG_structure_type | DW_TAG_class_type | DW_TAG_union_type if links < LINKS => {
                (plain, self.value(target, &place, links + 1).1)
            }
            _ => (plain, vec![]),
        }
    }

    /// The text of an Arduino String object.
    fn string(&self, members: &[Variable], place: &Place, at: At) -> Option<String> {
        if self.name(at)? != "String" || !members.iter().any(|m| m.name == "buffer") {
            return None;
        }
        let member = |name: &str| {
            let (at, _) = self.children(at).into_iter().find(|&(at, _)| self.name(at).as_deref() == Some(name))?;
            let bytes = place.read(self.avr, self.offset(at)?, 2)?;
            Some(unsigned(&bytes) as u16)
        };
        let (buffer, length) = (member("buffer")?, member("len")?);
        if buffer == 0 { Some("\"\"".into()) } else { self.text(&Place::Ram(buffer), length.into()) }
    }

    /// Bytes from the start of an object to a member.
    fn offset(&self, member: At) -> Option<usize> {
        match self.attribute(member, DW_AT_data_member_location) {
            None => Some(0),
            Some(AttributeValue::Exprloc(expression)) => {
                let mut operations = expression.operations(self.symbols.units[member.0].encoding());
                match operations.next().ok()?? {
                    gimli::Operation::PlusConstant { value } => value.try_into().ok(),
                    _ => None,
                }
            }
            Some(value) => value.udata_value()?.try_into().ok(),
        }
    }

    fn members(&mut self, at: At, place: &Place, links: usize) -> Vec<Variable> {
        let mut members = vec![];
        for (member, tag) in self.children(at) {
            let hidden = self.attribute(member, DW_AT_artificial).is_some()
                || self.attribute(member, DW_AT_declaration).is_some()
                || self.attribute(member, DW_AT_external).is_some();
            if !matches!(tag, DW_TAG_member | DW_TAG_inheritance) || hidden {
                continue;
            }
            let (Some(kind), Some(offset)) = (self.target(member), self.offset(member)) else { continue };
            let name = self.name(member).unwrap_or_else(|| self.type_name(Some(kind), 0));
            let place = place.part(offset);
            members.push(match self.size(member, DW_AT_bit_size) {
                Some(bits) => self.bits(name, member, kind, &place, bits),
                None => self.describe(name, Some(kind), Some(&place), links),
            });
        }
        members
    }

    fn bits(&mut self, name: String, member: At, kind: At, place: &Place, bits: usize) -> Variable {
        let value = || {
            let size = self.size(member, DW_AT_byte_size).or_else(|| self.size_of(kind))?;
            // The older form counts from the highest bit of the storage.
            let shift = match self.size(member, DW_AT_bit_offset) {
                Some(offset) => (8 * size).checked_sub(offset + bits)?,
                None => self.size(member, DW_AT_data_bit_offset)?,
            };
            let place = place.part(shift / 8);
            let bytes = place.read(self.avr, 0, (shift % 8 + bits).div_ceil(8))?;
            let raw =
                unsigned(&bytes) >> (shift % 8) & (1u64.checked_shl(bits as u32).unwrap_or(0).wrapping_sub(1));
            let (bare, tag) = self.bare(kind)?;
            let bytes = raw.to_le_bytes();
            let bytes = &bytes[..self.size_of(kind)?.min(8)];
            if tag == DW_TAG_enumeration_type {
                Some(self.constant(bare, bytes))
            } else {
                self.base(bare, bytes, Some(bits as u32))
            }
        };
        let value = value();
        Variable { name, kind: self.type_name(Some(kind), 0), value, children: vec![] }
    }

    fn array(
        &mut self,
        element: At,
        lengths: &[usize],
        place: &Place,
        links: usize,
    ) -> (Option<String>, Vec<Variable>) {
        let (&length, inner) = lengths.split_first().unwrap_or((&0, &[]));
        let size = self.size_of(element).unwrap_or(0) * inner.iter().product::<usize>();
        let is_char = || {
            let (bare, tag) = self.bare(element)?;
            (tag == DW_TAG_base_type && self.name(bare)? == "char").then_some(())
        };
        if inner.is_empty() && is_char().is_some() {
            return (self.text(place, length), vec![]);
        }
        let mut children = vec![];
        for i in 0..length.min(ELEMENTS).min(self.left) {
            let (name, place) = (format!("[{i}]"), place.part(i * size));
            children.push(if inner.is_empty() {
                self.describe(name, Some(element), Some(&place), links)
            } else {
                let kind = inner.iter().fold(self.type_name(Some(element), 0), |name, n| format!("{name}[{n}]"));
                let (value, children) = self.array(element, inner, &place, links);
                Variable { name, kind, value, children }
            });
        }
        let known = children.iter().map(|c| c.value.as_deref().unwrap_or("?")).take(TEXT / 2);
        let mut summary = known.collect::<Vec<_>>().join(", ");
        if length > children.len() {
            summary += ", …";
            let name = format!("{} more", length - children.len());
            children.push(Variable { name, kind: String::new(), value: Some(String::new()), children: vec![] });
        }
        (Some(format!("{{{}}}", shorten(summary))), children)
    }

    /// The text for a value and what is inside it.
    fn value(&mut self, kind: At, place: &Place, links: usize) -> (Option<String>, Vec<Variable>) {
        let Some((at, tag)) = self.bare(kind) else { return (None, vec![]) };
        let bytes = |size: usize| place.read(self.avr, 0, size);
        let size = self.size(at, DW_AT_byte_size).unwrap_or(2);
        match tag {
            DW_TAG_base_type => (bytes(size.min(8)).and_then(|b| self.base(at, &b, None)), vec![]),
            DW_TAG_enumeration_type => (bytes(size.min(8)).map(|b| self.constant(at, &b)), vec![]),
            DW_TAG_pointer_type => match bytes(2) {
                Some(bytes) => {
                    let (value, children) = self.pointer(at, &bytes, links);
                    (Some(value), children)
                }
                None => (None, vec![]),
            },
            DW_TAG_reference_type | DW_TAG_rvalue_reference_type => match (bytes(2), self.target(at)) {
                (Some(bytes), Some(target)) => self.value(target, &Place::Ram(unsigned(&bytes) as u16), links),
                _ => (None, vec![]),
            },
            DW_TAG_array_type => match self.target(at) {
                Some(element) => self.array(element, &self.lengths(at), place, links),
                None => (None, vec![]),
            },
            DW_TAG_structure_type | DW_TAG_class_type | DW_TAG_union_type => {
                let members = self.members(at, place, links);
                if let Some(text) = self.string(&members, place, at) {
                    return (Some(text), vec![]);
                }
                let known: Vec<_> =
                    members.iter().map(|m| format!("{}: {}", m.name, m.value.as_deref().unwrap_or("?"))).collect();
                (Some(format!("{{{}}}", shorten(known.join(", ")))), members)
            }
            _ => (None, vec![]),
        }
    }

    fn describe(&mut self, name: String, kind: Option<At>, place: Option<&Place>, links: usize) -> Variable {
        let (mut value, mut children) = (None, vec![]);
        if self.left > 0 {
            self.left -= 1;
            if let (Some(kind), Some(place)) = (kind, place) {
                (value, children) = self.value(kind, place, links);
            }
        }
        Variable { name, kind: self.type_name(kind, 0), value, children }
    }

    /// Whether the registers of a variable still hold it. This compiler only notices when a new
    /// value starts at the same register, so look for others that cover a part of the variable.
    fn intact(&self, registers: u32, from: u32, to: u32, pc: u32) -> bool {
        let first = registers.trailing_zeros();
        let written = |from: u32, to: u32| {
            let (mut at, mut written, mut again) = (from, 0, 0);
            let mut before = None;
            while at < to
                && let Some(i) = self.avr.instruction(at)
            {
                written |= u64::from(i.writes & registers);
                let upper = i.writes.checked_shr(first).unwrap_or(0) & 1 != 0 && is_upper_part(before, &i, first);
                // The compiler ends the range at a normal call, but not at a helper for arithmetic.
                if upper || is_call(&i) && registers & CALL_USED != 0 {
                    written |= LOST;
                }
                // A loop can come back with what happens further down.
                if i.jump.is_some_and(|to| to <= pc) {
                    again = written;
                }
                at += i.size;
                before = Some(i);
            }
            (written, again)
        };
        let all = written(from, pc).0 | written(pc, to).1;
        all == 0 || all == u64::from(registers)
    }

    fn place(&self, at: At, scope: Option<Range>, frames: &[Frame]) -> Option<Place> {
        if let Some(value) = self.attribute(at, DW_AT_const_value) {
            let bytes = match value {
                AttributeValue::Block(bytes) => bytes.slice().to_vec(),
                AttributeValue::Udata(n) => n.to_le_bytes().to_vec(),
                value => value.sdata_value()?.to_le_bytes().to_vec(),
            };
            return Some(Place::Bytes(bytes.into_iter().map(Some).collect()));
        }
        let (symbols, avr, pc) = (self.symbols, self.avr, frames[0].at);
        let (unit, expression, range) = symbols.expression(at, DW_AT_location, pc)?;
        let finder = Finder { symbols, avr, frames };
        let registers = finder.registers(unit, expression);
        if registers != 0 {
            // Without a range the variable stays there as long as it exists.
            let range = range.or(scope)?;
            if !self.intact(registers, range.begin as u32, range.end as u32, pc) {
                return None;
            }
        }
        finder.place(unit, expression)
    }

    /// Variables of a block in the first function, or of the whole program.
    pub fn read(
        &mut self,
        variables: &[symbols::Variable],
        scope: Option<Range>,
        frames: &[Frame],
    ) -> Vec<Variable> {
        let mut read = |v: &symbols::Variable| {
            let place = self.place(v.entry, scope, frames);
            self.describe(v.name.clone(), v.kind, place.as_ref(), 0)
        };
        variables.iter().map(&mut read).collect()
    }
}
