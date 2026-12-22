//! What the compiler says about a program: which line each instruction belongs to, which functions
//! are active there, and where their variables are.
use crate::Result;
use gimli::{
    AttributeValue, DebuggingInformationEntry, DwAt, EndianSlice, LittleEndian, Range, UnitOffset, constants::*,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) type Reader<'a> = EndianSlice<'a, LittleEndian>;
pub(super) type Entry<'e, 'a> = DebuggingInformationEntry<'e, 'e, Reader<'a>>;
/// An entry of the debug information: the index of its unit and its place there.
pub(super) type At = (usize, UnitOffset);

/// Origins and specifications that one entry leads to. Compilers use two.
const HOPS: usize = 4;

/// A line of a file that the user can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Line {
    pub file: usize,
    pub number: u32,
}

#[derive(Debug)]
struct Row {
    at: u32,
    line: Option<Line>,
    /// A good place to stop: all earlier lines have finished.
    statement: bool,
    end: bool,
}

#[derive(Debug)]
pub(super) struct Variable {
    pub name: String,
    pub entry: At,
    pub kind: Option<At>,
}

/// A function, a call merged into it, or a pair of braces with variables.
#[derive(Debug)]
pub(super) struct Block {
    ranges: Vec<Range>,
    parent: Option<usize>,
    /// Name of a merged function, and the line that calls it.
    pub merged: Option<(String, Option<Line>)>,
    pub variables: Vec<Variable>,
}

#[derive(Debug)]
pub(super) struct Function {
    pub name: String,
    pub entry: At,
    pub start: u32,
    /// The first block is the function itself. Parents come before their children.
    pub blocks: Vec<Block>,
    /// What is known about the arguments of calls, by the address that they return to.
    pub sites: HashMap<u32, At>,
}

impl Function {
    pub fn contains(&self, at: u32) -> bool {
        self.blocks[0].contains(at)
    }

    /// The compiler gives interrupt handlers this name.
    pub fn is_interrupt(&self) -> bool {
        self.name.starts_with("__vector_")
    }

    /// The blocks around an address, outermost first.
    pub fn chain(&self, at: u32) -> Vec<usize> {
        let mut chain = vec![0];
        for (i, block) in self.blocks.iter().enumerate().skip(1) {
            if block.parent == chain.last().copied() && block.contains(at) {
                chain.push(i);
            }
        }
        chain
    }

    /// The merged calls around an address, outermost first.
    pub fn calls(&self, at: u32) -> Vec<usize> {
        self.chain(at).into_iter().filter(|&b| self.blocks[b].merged.is_some()).collect()
    }
}

impl Block {
    /// From the first to the last address. The compiler can mix other code in.
    pub fn span(&self) -> Option<Range> {
        let begin = self.ranges.iter().map(|r| r.begin).min()?;
        Some(Range { begin, end: self.ranges.iter().map(|r| r.end).max()? })
    }

    fn contains(&self, at: u32) -> bool {
        self.ranges.iter().any(|r| (r.begin..r.end).contains(&at.into()))
    }
}

pub(super) struct Symbols<'a> {
    pub dwarf: gimli::Dwarf<Reader<'a>>,
    pub units: Vec<gimli::Unit<Reader<'a>>>,
    pub frames: gimli::DebugFrame<Reader<'a>>,
    /// The files of the user, under the names that the editor uses.
    pub files: Vec<String>,
    rows: Vec<Row>,
    pub functions: Vec<Function>,
    pub globals: Vec<Variable>,
    /// Class or namespace of a member, by its place in the debug information.
    owners: HashMap<usize, String>,
}

/// The contents of a section of a 32-bit little-endian ELF file, or nothing.
fn section<'a>(elf: &'a [u8], name: &str) -> &'a [u8] {
    let long = |at: usize| Some(u32::from_le_bytes(elf.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    let short = |at: usize| Some(usize::from(u16::from_le_bytes(elf.get(at..at + 2)?.try_into().ok()?)));
    let find = || {
        let (table, count, names) = (long(32)?, short(48)?, short(50)?);
        let header = |n: usize| table.checked_add(40 * n);
        let names = elf.get(long(header(names)? + 16)?..)?;
        (0..count).find_map(|n| {
            let at = header(n)?;
            let found = names.get(long(at)?..)?.strip_prefix(name.as_bytes())?.first() == Some(&0);
            let start = long(at + 16)?;
            found.then(|| elf.get(start..start.checked_add(long(at + 20)?)?))?
        })
    };
    find().unwrap_or_default()
}

/// A path with forward slashes and without `.` and `..`.
fn resolved(path: &str) -> String {
    let mut parts: Vec<&str> = vec![];
    for part in path.split(['/', '\\']) {
        match part {
            "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts.join("/")
}

impl<'a> Symbols<'a> {
    /// `name` turns the path of a source file into the name that the editor uses, or nothing for
    /// files that the user did not write.
    pub fn load(elf: &'a [u8], name: &dyn Fn(&str) -> Option<String>) -> Result<Self> {
        let reader = |bytes| EndianSlice::new(bytes, LittleEndian);
        let dwarf = gimli::Dwarf::load(|id| Ok::<_, gimli::Error>(reader(section(elf, id.name()))))?;
        let mut frames = gimli::DebugFrame::from(reader(section(elf, ".debug_frame")));
        frames.set_address_size(4);
        let mut units = vec![];
        let mut headers = dwarf.units();
        while let Some(header) = headers.next()? {
            units.push(dwarf.unit(header)?);
        }
        let mut symbols = Self {
            dwarf,
            units,
            frames,
            files: vec![],
            rows: vec![],
            functions: vec![],
            globals: vec![],
            owners: HashMap::new(),
        };
        symbols.read_owners()?;
        for unit in 0..symbols.units.len() {
            let files = symbols.read_lines(unit, name)?;
            symbols.read_unit(unit, &files)?;
        }
        symbols.rows.sort_by_key(|row| (row.at, !row.end));
        symbols.functions.sort_by_key(|f| f.start);
        symbols.adopt_merged_code();
        if symbols.functions.is_empty() || symbols.files.is_empty() {
            return Err("The build has no debug information".into());
        }
        Ok(symbols)
    }

    pub fn text(&self, unit: usize, value: AttributeValue<Reader<'a>>) -> Option<String> {
        let text = self.dwarf.attr_string(&self.units[unit], value).ok()?;
        Some(text.to_string_lossy().into_owned())
    }

    /// Follow a reference to another entry.
    pub fn follow(&self, unit: usize, value: AttributeValue<Reader<'a>>) -> Option<At> {
        match value {
            AttributeValue::UnitRef(at) => Some((unit, at)),
            AttributeValue::DebugInfoRef(at) => {
                (0..self.units.len()).find_map(|unit| Some((unit, at.to_unit_offset(&self.units[unit].header)?)))
            }
            _ => None,
        }
    }

    /// An attribute of an entry or of the declaration that it completes.
    pub fn attribute(&self, at: At, name: DwAt) -> Option<(usize, AttributeValue<Reader<'a>>)> {
        self.search(at, |unit, entry| Some((unit, entry.attr_value(name).ok()??)))
    }

    /// The expression that holds at an address, from an attribute with one or with a list of them,
    /// and the addresses at which a list says so.
    pub fn expression(
        &self,
        at: At,
        name: DwAt,
        pc: u32,
    ) -> Option<(usize, gimli::Expression<Reader<'a>>, Option<Range>)> {
        let (unit, value) = self.attribute(at, name)?;
        if let AttributeValue::Exprloc(expression) = value {
            return Some((unit, expression, None));
        }
        let mut list = self.dwarf.attr_locations(&self.units[unit], value).ok()??;
        while let Some(entry) = list.next().ok()? {
            if (entry.range.begin..entry.range.end).contains(&pc.into()) {
                return Some((unit, entry.data, Some(entry.range)));
            }
        }
        None
    }

    fn search<T>(&self, at: At, mut look: impl FnMut(usize, &Entry<'_, 'a>) -> Option<T>) -> Option<T> {
        let mut at = at;
        for _ in 0..HOPS {
            let entry = self.units[at.0].entry(at.1).ok()?;
            if let Some(found) = look(at.0, &entry) {
                return Some(found);
            }
            let origin = [DW_AT_abstract_origin, DW_AT_specification]
                .into_iter()
                .find_map(|name| entry.attr_value(name).ok()?)?;
            at = self.follow(at.0, origin)?;
        }
        None
    }

    /// A name such as `Motor::set`.
    fn full_name(&self, at: At) -> Option<String> {
        let (unit, value) = self.attribute(at, DW_AT_name)?;
        let name = self.text(unit, value)?;
        let owner = self.search(at, |unit, entry| self.owners.get(&self.place(unit, entry.offset())));
        Some(owner.map_or(name.clone(), |owner| format!("{owner}::{name}")))
    }

    /// Where an entry is in the whole debug information.
    fn place(&self, unit: usize, at: UnitOffset) -> usize {
        at.to_debug_info_offset(&self.units[unit].header).map_or(usize::MAX, |at| at.0)
    }

    fn read_owners(&mut self) -> Result<()> {
        let mut owners = HashMap::new();
        for (index, unit) in self.units.iter().enumerate() {
            // The names of the scopes around an entry. Functions are no scope: their insides are local.
            let mut scopes: Vec<Option<String>> = vec![];
            let mut entries = unit.entries();
            let mut depth = 0;
            while let Some((step, entry)) = entries.next_dfs()? {
                depth += step;
                scopes.truncate(depth.max(0) as usize);
                let outer = scopes.last().cloned().flatten();
                let name = |entry: &Entry<'_, 'a>| self.text(index, entry.attr_value(DW_AT_name).ok()??);
                scopes.push(match entry.tag() {
                    DW_TAG_class_type | DW_TAG_structure_type | DW_TAG_union_type | DW_TAG_namespace => {
                        name(entry).map(|name| outer.map_or(name.clone(), |outer| format!("{outer}::{name}")))
                    }
                    DW_TAG_subprogram | DW_TAG_member | DW_TAG_variable => {
                        if let Some(outer) = outer {
                            owners.insert(self.place(index, entry.offset()), outer);
                        }
                        None
                    }
                    _ => None,
                });
            }
        }
        self.owners = owners;
        Ok(())
    }

    /// Add the line table of a unit. Returns which file of the user each file number is.
    fn read_lines(&mut self, unit: usize, name: &dyn Fn(&str) -> Option<String>) -> Result<HashMap<u64, usize>> {
        let mut known = HashMap::new();
        let Some(program) = self.units[unit].line_program.clone() else { return Ok(known) };
        let folder = self.units[unit].comp_dir.map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
        let header = program.header();
        let first = u64::from(header.version() < 5);
        for (number, file) in (first..).zip(header.file_names()) {
            let mut path = self.text(unit, file.path_name()).unwrap_or_default();
            let parent = file.directory(header).and_then(|dir| self.text(unit, dir));
            for parent in parent.iter().chain([&folder]) {
                if !std::path::Path::new(&path).is_absolute() && !path.starts_with('/') {
                    path = format!("{parent}/{path}");
                }
            }
            if let Some(name) = name(&resolved(&path)) {
                let index = self.files.iter().position(|f| *f == name).unwrap_or_else(|| {
                    self.files.push(name);
                    self.files.len() - 1
                });
                known.insert(number, index);
            }
        }
        let mut rows = program.rows();
        let mut sequence: Vec<Row> = vec![];
        while let Some((_, row)) = rows.next_row()? {
            let number = row.line().map_or(0, |n| n.get() as u32);
            let line = known.get(&row.file_index()).filter(|_| number != 0).map(|&file| Line { file, number });
            let (statement, end) = (row.is_stmt(), row.end_sequence());
            sequence.push(Row { at: row.address() as u32, line, statement, end });
            if end {
                // The linker moves the code it dropped to address zero, where the vectors are.
                if sequence[0].at != 0 {
                    self.rows.append(&mut sequence);
                }
                sequence.clear();
            }
        }
        Ok(known)
    }

    fn ranges(&self, unit: usize, entry: &Entry<'_, 'a>) -> Result<Vec<Range>> {
        let mut ranges = vec![];
        let mut all = self.dwarf.die_ranges(&self.units[unit], entry)?;
        while let Some(range) = all.next()? {
            if range.begin != 0 && range.begin < range.end {
                ranges.push(range);
            }
        }
        Ok(ranges)
    }

    /// Add the functions and global variables of a unit.
    fn read_unit(&mut self, unit: usize, files: &HashMap<u64, usize>) -> Result<()> {
        enum Inside {
            Unit,
            Function(usize),
            Nothing,
        }
        let mut functions: Vec<Function> = vec![];
        let mut globals = vec![];
        let mut parents: Vec<Inside> = vec![];
        let mut entries = self.units[unit].entries();
        let mut depth = 0;
        while let Some((step, entry)) = entries.next_dfs()? {
            depth += step;
            parents.truncate(depth.max(0) as usize);
            let at = (unit, entry.offset());
            let call = || {
                let AttributeValue::FileIndex(file) = entry.attr_value(DW_AT_call_file).ok()?? else {
                    return None;
                };
                let number = entry.attr_value(DW_AT_call_line).ok()??.udata_value()? as u32;
                Some(Line { file: *files.get(&file)?, number })
            };
            let inside = match (parents.last(), entry.tag()) {
                (None, _) | (Some(Inside::Unit), DW_TAG_namespace) => Inside::Unit,
                (Some(Inside::Unit), DW_TAG_subprogram) => {
                    let ranges = self.ranges(unit, entry)?;
                    match ranges.iter().map(|r| r.begin).min() {
                        Some(start) => {
                            let name = self.full_name(at).unwrap_or_else(|| "?".into());
                            let block = Block { ranges, parent: None, merged: None, variables: vec![] };
                            let (start, blocks, sites) = (start as u32, vec![block], HashMap::new());
                            functions.push(Function { name, entry: at, start, blocks, sites });
                            Inside::Function(0)
                        }
                        None => Inside::Nothing,
                    }
                }
                (Some(Inside::Unit), DW_TAG_variable) => {
                    // File numbers belong to their own unit.
                    let mine = matches!(self.attribute(at, DW_AT_decl_file),
                        Some((from, AttributeValue::FileIndex(file))) if from == unit && files.contains_key(&file));
                    if mine
                        && entry.attr_value(DW_AT_location)?.is_some()
                        && let Some(variable) = self.variable(at)
                    {
                        globals.push(variable);
                    }
                    Inside::Nothing
                }
                (Some(&Inside::Function(parent)), tag) => {
                    let Function { blocks, sites, .. } = functions.last_mut().expect("inside a function");
                    match tag {
                        DW_TAG_GNU_call_site => {
                            if let Some(AttributeValue::Addr(back)) = entry.attr_value(DW_AT_low_pc)? {
                                sites.insert(back as u32, at);
                            }
                            Inside::Nothing
                        }
                        DW_TAG_lexical_block | DW_TAG_inlined_subroutine => {
                            let ranges = self.ranges(unit, entry)?;
                            let merged = (tag == DW_TAG_inlined_subroutine).then(|| {
                                let name = self.full_name(at).unwrap_or_else(|| "?".into());
                                (name, call())
                            });
                            blocks.push(Block { ranges, parent: Some(parent), merged, variables: vec![] });
                            Inside::Function(blocks.len() - 1)
                        }
                        DW_TAG_formal_parameter | DW_TAG_variable => {
                            blocks[parent].variables.extend(self.variable(at));
                            Inside::Nothing
                        }
                        _ => Inside::Nothing,
                    }
                }
                _ => Inside::Nothing,
            };
            parents.push(inside);
        }
        self.functions.append(&mut functions);
        for global in globals {
            if !self.globals.iter().any(|g| g.name == global.name) {
                self.globals.push(global);
            }
        }
        Ok(())
    }

    /// A variable that the user could know.
    fn variable(&self, at: At) -> Option<Variable> {
        let name = self.full_name(at)?;
        // Compilers and system headers use names with two underscores.
        let hidden = self.attribute(at, DW_AT_artificial).is_some() && name != "this" || name.starts_with("__");
        let kind = self.attribute(at, DW_AT_type).and_then(|(unit, value)| self.follow(unit, value));
        (!hidden).then_some(Variable { name, entry: at, kind })
    }

    /// Give code from elsewhere that was merged into a function of the user, such as `_delay_ms`,
    /// to the line that calls it. Otherwise nothing could stop at that line.
    fn adopt_merged_code(&mut self) {
        let Self { rows, functions, .. } = self;
        for block in functions.iter_mut().flat_map(|f| &mut f.blocks) {
            let Some((_, Some(caller))) = block.merged else { continue };
            let mut inside: Vec<_> = rows.iter_mut().filter(|r| !r.end && block.contains(r.at)).collect();
            if !inside.is_empty() && inside.iter().all(|r| r.line.is_none()) {
                inside.iter_mut().for_each(|r| r.line = Some(caller));
                (block.merged, block.variables) = (None, vec![]);
            }
        }
    }

    /// What the caller passed in a register, from the entry of a call.
    pub fn argument(&self, site: At, register: u16) -> Option<gimli::Expression<Reader<'a>>> {
        let unit = &self.units[site.0];
        let mut tree = unit.entries_tree(Some(site.1)).ok()?;
        let mut arguments = tree.root().ok()?.children();
        while let Some(argument) = arguments.next().ok()? {
            let expression = |name| match argument.entry().attr_value(name).ok()?? {
                AttributeValue::Exprloc(expression) => Some(expression),
                _ => None,
            };
            let place = expression(DW_AT_location).and_then(|e| e.operations(unit.encoding()).next().ok()?);
            if matches!(place, Some(gimli::Operation::Register { register: r }) if r.0 == register) {
                return expression(DW_AT_GNU_call_site_value);
            }
        }
        None
    }

    pub fn function_at(&self, at: u32) -> Option<usize> {
        // Parts of a function can be elsewhere, so the last one that starts before is only likely.
        let likely = self.functions.partition_point(|f| f.start <= at).checked_sub(1);
        likely
            .filter(|&f| self.functions[f].contains(at))
            .or_else(|| self.functions.iter().position(|f| f.contains(at)))
    }

    /// The line that an instruction belongs to, if the user wrote it.
    pub fn line_at(&self, at: u32) -> Option<Line> {
        let row = &self.rows[self.rows.partition_point(|row| row.at <= at).checked_sub(1)?];
        row.line.filter(|_| !row.end)
    }

    /// The lines of a function at which it can stop, in address order.
    fn statements<'s>(&'s self, function: &'s Function) -> impl Iterator<Item = (u32, Line)> + 's {
        let rows = self.rows.iter().filter(|row| row.statement && !row.end && function.contains(row.at));
        rows.filter_map(|row| Some((row.at, row.line?)))
    }

    /// Where the first statement of a function starts, after it saved registers and made room for
    /// its variables.
    fn body(&self, function: &Function) -> u32 {
        self.statements(function).nth(1).map_or(function.start, |(at, _)| at)
    }

    pub fn is_library(&self, file: usize) -> bool {
        self.files[file].starts_with("libraries/")
    }

    /// Functions that the user wrote in the sketch itself.
    fn sketch_functions(&self) -> impl Iterator<Item = &Function> {
        self.functions.iter().filter(|f| {
            !f.name.starts_with("_GLOBAL__") && self.line_at(f.start).is_some_and(|l| !self.is_library(l.file))
        })
    }

    /// Where the functions of the sketch begin.
    pub fn sketch_entries(&self) -> BTreeSet<u32> {
        self.sketch_functions().map(|f| self.body(f)).collect()
    }

    /// Where the lines of the sketch begin.
    pub fn sketch_lines(&self) -> BTreeSet<u32> {
        self.sketch_functions()
            .flat_map(|f| {
                let body = self.body(f);
                self.statements(f).map(|(at, _)| at).filter(move |&at| at >= body)
            })
            .collect()
    }

    /// The start of the function with this name.
    pub fn entry_of(&self, name: &str) -> Option<u32> {
        self.functions.iter().find(|f| f.name == name).map(|f| self.body(f))
    }

    /// Places to stop after an address of a function: other lines, and the same line once a loop
    /// comes back to it. Leaves out calls merged into the function that are not around the address
    /// already, unless `into` asks for them.
    pub fn next_lines(
        &self,
        function: &Function,
        calls: &[usize],
        line: Option<Line>,
        at: u32,
        into: bool,
    ) -> BTreeSet<u32> {
        self.statements(function)
            .filter(|&(row, next)| Some(next) != line || row <= at)
            .filter(|&(row, _)| into || calls.starts_with(&function.calls(row)))
            .map(|(row, _)| row)
            .collect()
    }

    /// Where a breakpoint stops: the first line from `number` on that has code, and one address in
    /// every copy of it.
    pub fn locate(&self, file: &str, number: u32) -> Option<(u32, BTreeSet<u32>)> {
        let file = self.files.iter().position(|f| f == file)?;
        let rows = || self.rows.iter().filter(|r| r.statement && !r.end);
        let lines = rows().filter_map(|r| r.line).filter(|l| l.file == file && l.number >= number);
        let found = lines.min()?;
        let mut copies: BTreeMap<(usize, Vec<usize>), u32> = BTreeMap::new();
        for row in rows().filter(|r| r.line == Some(found)) {
            if let Some(index) = self.function_at(row.at) {
                let function = &self.functions[index];
                let at = if row.at == function.start { self.body(function) } else { row.at };
                copies.entry((index, function.calls(row.at))).or_insert(at);
            }
        }
        let places: BTreeSet<u32> = copies.into_values().collect();
        // The head of a function stands for its first line.
        let line = places.first().and_then(|at| self.line_at(*at)).filter(|l| l.file == file).unwrap_or(found);
        (!places.is_empty()).then_some((line.number, places))
    }
}
