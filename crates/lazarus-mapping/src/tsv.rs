//! The mapping file format: tab-separated values, one row per name.
//!
//! The first line is the header [`TSV_HEADER`]. Every other row names one thing and says on its
//! own what it belongs to, so rows can be in any order.
//!
//! | `kind`   | filled columns                                                   |
//! |----------|------------------------------------------------------------------|
//! | `class`  | `class`, `name` (may include a package path, e.g. `pkg/MyClass`) |
//! | `field`  | `class`, `member`, `desc`, `name` (optional `TargetClass.name` or `target` col) |
//! | `method` | `class`, `member`, `desc`, `name` (optional `TargetClass.name` or `target` col) |
//! | `param`  | `class`, `member`, `desc`, `slot`, `name`                        |
//! | `local`  | `class`, `member`, `desc`, `slot`, `start`, `name`               |
//! | `jni`    | `class`, `member`, `desc`, `name` (`library:...`, see below)     |
//! | `sync`   | `class`, `member`, `desc` (a method that must not block, see below) |
//! | `maybe_async` | `class`, `member`, `desc` (a static or independent instance method that suspends only on a blocking path) |
//! | `cs2`    | `class`, `member`, `desc`, `slot` (original opcode), `name` (cache opcode) |
//! | `applet` | `name` (an applet parameter, `name` or `name=value`, see below)   |
//!
//! `class`, `member` and `desc` identify the original JVM class, member and descriptor.
//! For renames, `name` is the readable name. Leave unused cells empty. All rows except
//! `param` and `local` may have a `comment`, in which `\\`, `\t`, `\n` and `\r` are escaped.
//! Quotes have no special meaning.
//!
//! Static fields and static methods may be relocated to another class or package in either of two
//! equivalent ways:
//! - Qualifying `name` with a target class/package path: `pkg/TargetClass.newName` or `TargetClass.newName`
//! - Using the optional 9th `target` column (`TSV_HEADER_WITH_TARGET`): `target = pkg/TargetClass`
//!
//! If the target class path does not match an existing class in the JAR, a new class is created at
//! that package path automatically.
//!
//! `slot` is the JVM local variable slot (`this` is slot 0 of an instance method; `long` and
//! `double` take two). One slot can hold several variables, which `start` tells apart: it is the
//! **byte offset** of the instruction following the variable's first store, or 0 for the variable
//! that holds the value present at method entry.
//!
//! A `jni` row ties a member of this client to a native library (`std/csrc/<library>`) that
//! names everything after itself rather than after one revision's obfuscated names. Its `name` is
//! `<library>:` followed by
//! - `<Class>.<name>` for a native method: the library's `Java_<library>_<Class>_<name>` export, as
//!   though `<library>.<Class>` declared `native <name>`;
//! - `<name><desc>` for a method the library calls back, which it looks up as `<name>`;
//! - `<name>:<desc>` for a field the library reads or writes, which it looks up as `<name>`.
//!
//! A `sync` row names a method that is emitted as plain synchronous code although it can reach a
//! blocking call (one that waits for another thread, a timer or the network), so that its callers
//! need not be `async`. It is for blocking calls on paths that do not run in the browser, or whose
//! wait does not matter there: inside the method, `Thread.sleep`/`join` and calls to `async`
//! methods do not wait, and `Object.wait` throws rather than block. A method that uses the result of
//! such a call cannot be synchronous; the decompiler warns and keeps it `async`. The `comment` says
//! why the method may skip the wait.
//!
//! A `maybe_async` row keeps every Java wait. A call returns its result directly if it finishes
//! synchronously, or a Promise if it suspends. This is useful for per-component and per-opcode calls.
//! Instance methods must have a single declaration and implementation across the hierarchy.
//!
//! A `cs2` row selects the method that builds the clientscript opcode lookup table. Its
//! `slot` is the original client opcode and `name` is the opcode used by the cache.
//! Both are unsigned 16-bit decimal numbers, each unique within that method. For example,
//! `cs2\twc\tn\t(I)[Lrc;\t809\t\t66` maps the client's 809 to cache opcode 66.
//! Leave `start` and `target` empty. An optional `comment` can name the instruction.
//!
//! An `applet` row documents an applet parameter the client reads (`Applet.getParameter`): `name`
//! is the parameter, or `parameter=value` for one the client's `jav_config.ws` sets, and `comment`
//! says what it does. The decompiler detects named lookups automatically. A row overrides the
//! starter setting in `dist/jav_config.ws`, including leaving that name unset, and documents it
//! in the client's README.
//!
//! A `sync`, `maybe_async` or `cs2` row can annotate an unnamed class by its original JVM name.
//! A `field`, `method` or `jni` row needs a `class` row for its class, and a `param` or
//! `local` row needs the `method` row for its method.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The standard 8-column header of a mapping file.
pub const TSV_HEADER: &str = "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment";

/// Optional 9-column header with a dedicated `target` column for relocating static members to
/// another class or package.
pub const TSV_HEADER_WITH_TARGET: &str =
    "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment\ttarget";

const COLUMNS: [&str; 9] = [
    "kind", "class", "member", "desc", "slot", "start", "name", "comment", "target",
];
const CLASS: usize = 1;
const MEMBER: usize = 2;
const DESC: usize = 3;
const SLOT: usize = 4;
const START: usize = 5;
const NAME: usize = 6;
const COMMENT: usize = 7;
const TARGET: usize = 8;

#[derive(Debug, Error)]
pub enum MappingError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error(
        "line 1 must be the tab-separated header `kind class member desc slot start name comment`, found {0:?}"
    )]
    InvalidHeader(String),

    #[error("malformed mapping line {line}: {message}")]
    MalformedLine { line: usize, message: String },
}

pub type Result<T> = std::result::Result<T, MappingError>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MethodMapping {
    pub mapped_name: String,
    /// Optional target class or package/class path to relocate this static method into
    /// (e.g. `Occlude` or `jagex4/util/MathUtils`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    pub params: BTreeMap<u16, String>,
    /// `slot -> name`, taken from the `local` row with the lowest `start` for that slot
    /// (i.e. the first variable that lives in the slot).
    pub locals: BTreeMap<u16, String>,
    /// Every `local` row in file order, kept so a slot that holds several distinct variables
    /// (sibling scopes / live-range webs) round-trips losslessly.
    #[serde(default)]
    pub local_entries: Vec<LocalMapping>,
    pub comment: Option<String>,
}

/// One `local` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalMapping {
    pub slot: u16,
    /// Byte offset of the instruction following the variable's first store, or 0.
    pub start: u32,
    pub mapped_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FieldMapping {
    pub mapped_name: String,
    /// Optional target class or package/class path to relocate this static field into
    /// (e.g. `Occlude` or `jagex4/util/MathUtils`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    pub comment: Option<String>,
}

/// One `jni` row: what a native library calls a member of this client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JniMapping {
    /// The library, as the client loads it (`sw3d` for `sw3d.dll`).
    pub library: String,
    /// `Class.name` for a native method, `name(params)ret` for a method the library calls back,
    /// `name:descriptor` for a field it reaches.
    pub target: String,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClassMapping {
    pub mapped_name: String,
    /// `(obf_field_name, obf_descriptor) -> FieldMapping`
    pub fields: BTreeMap<(String, String), FieldMapping>,
    /// `(obf_method_name, obf_descriptor) -> MethodMapping`
    pub methods: BTreeMap<(String, String), MethodMapping>,
    /// `(obf_member_name, obf_descriptor) -> JniMapping`
    #[serde(default)]
    pub jni: BTreeMap<(String, String), JniMapping>,
    /// Methods marked by a `sync` row: `(obf_method_name, obf_descriptor) -> comment`
    #[serde(default)]
    pub sync: BTreeMap<(String, String), Option<String>>,
    /// Hot methods that return a Promise only when their execution actually suspends.
    #[serde(default)]
    pub maybe_async: BTreeMap<(String, String), Option<String>>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MappingSet {
    /// `obf_class_name -> ClassMapping`
    pub classes: BTreeMap<String, ClassMapping>,
    /// Original lookup method, then original clientscript opcode, to cache opcode.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cs2: BTreeMap<crate::MemberKey, BTreeMap<u16, Cs2Opcode>>,
    /// The client's applet parameters (`applet` rows), by name
    #[serde(default)]
    pub applet: BTreeMap<String, AppletParam>,
}

/// A clientscript instruction's opcode in the target cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cs2Opcode {
    pub opcode: u16,
    pub comment: Option<String>,
}

/// An applet parameter of the client (an `applet` row).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppletParam {
    /// its value in the client's `jav_config.ws`; none: not set there
    pub value: Option<String>,
    /// what it does
    pub comment: Option<String>,
}

/// One data row, padded to the full number of columns.
struct Row<'a> {
    line: usize,
    cells: [&'a str; COLUMNS.len()],
}

impl Row<'_> {
    fn error(&self, message: impl Into<String>) -> MappingError {
        MappingError::MalformedLine {
            line: self.line,
            message: message.into(),
        }
    }

    /// Check that exactly the `filled` columns (besides `kind`, `comment`, and `target`) have a value.
    fn expect(&self, filled: &[usize], may_comment: bool, may_target: bool) -> Result<()> {
        let kind = self.cells[0];
        for column in CLASS..COMMENT {
            let wanted = filled.contains(&column);
            if wanted == self.cells[column].is_empty() {
                let rule = if wanted { "needs a" } else { "must not have a" };
                return Err(self.error(format!("`{kind}` row {rule} `{}`", COLUMNS[column])));
            }
        }
        if !may_comment && !self.cells[COMMENT].is_empty() {
            return Err(self.error(format!("`{kind}` row must not have a `comment`")));
        }
        if !may_target && !self.cells[TARGET].is_empty() {
            return Err(self.error(format!("`{kind}` row must not have a `target`")));
        }
        Ok(())
    }

    fn split_member_name_and_target(&self) -> Result<(String, Option<String>)> {
        let raw_name = self.cells[NAME];
        let col_target = Some(self.cells[TARGET]).filter(|t| !t.is_empty());
        if let Some((lhs, rhs)) = raw_name.rsplit_once('.') {
            if lhs.is_empty() || rhs.is_empty() {
                return Err(self.error(format!(
                    "invalid qualified member name {raw_name:?}; expected `TargetClass.memberName`"
                )));
            }
            if col_target.is_some() {
                return Err(self.error(format!(
                    "member {} specifies both a qualified name {raw_name:?} and a `target` column",
                    self.describe_member()
                )));
            }
            Ok((rhs.to_string(), Some(lhs.to_string())))
        } else {
            Ok((raw_name.to_string(), col_target.map(str::to_string)))
        }
    }

    /// `library:target` of a `jni` row, checked against the member it binds.
    fn jni_mapping(&self) -> Result<JniMapping> {
        let raw = self.cells[NAME];
        let Some((library, target)) = raw
            .split_once(':')
            .filter(|(l, t)| !l.is_empty() && !t.is_empty())
        else {
            return Err(self.error(format!("jni name {raw:?} must be `library:...`")));
        };
        let is_method = self.cells[DESC].starts_with('(');
        let well_formed = if !is_method {
            target
                .split_once(':')
                .is_some_and(|(n, d)| !n.is_empty() && !d.is_empty())
        } else if let Some(at) = target.find('(') {
            at > 0
        } else {
            target
                .split_once('.')
                .is_some_and(|(c, m)| !c.is_empty() && !m.is_empty() && !m.contains(['.', ':']))
        };
        if !well_formed {
            let expected = if is_method {
                "`Class.name` or `name(params)ret`"
            } else {
                "`name:descriptor`"
            };
            return Err(self.error(format!(
                "jni binding {raw:?} of {} must be `library:` and {expected}",
                self.describe_member()
            )));
        }
        Ok(JniMapping {
            library: library.to_string(),
            target: target.to_string(),
            comment: self.comment(),
        })
    }

    fn number<T: std::str::FromStr>(&self, column: usize) -> Result<T> {
        self.cells[column].parse().map_err(|_| {
            self.error(format!(
                "`{}` is not a valid number: {:?}",
                COLUMNS[column], self.cells[column]
            ))
        })
    }

    fn comment(&self) -> Option<String> {
        Some(self.cells[COMMENT])
            .filter(|c| !c.is_empty())
            .map(unescape_cell)
    }

    fn member_key(&self) -> (String, String) {
        (self.cells[MEMBER].to_string(), self.cells[DESC].to_string())
    }

    fn describe_member(&self) -> String {
        format!(
            "{}.{} {}",
            self.cells[CLASS], self.cells[MEMBER], self.cells[DESC]
        )
    }
}

fn split_rows(input: &str) -> Result<Vec<Row<'_>>> {
    // spreadsheet programs may add a byte order mark, and may add or drop trailing tabs
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut lines = input.lines().enumerate();
    let Some((_, header)) = lines.next() else {
        return Err(MappingError::InvalidHeader(String::new()));
    };
    let header_trimmed = header.trim_end_matches('\t');
    let max_columns = if header_trimmed == TSV_HEADER {
        8
    } else if header_trimmed == TSV_HEADER_WITH_TARGET {
        9
    } else {
        return Err(MappingError::InvalidHeader(header.to_string()));
    };

    let mut rows = Vec::new();
    for (index, text) in lines {
        if text.trim().is_empty() {
            continue;
        }
        let mut row = Row {
            line: index + 1,
            cells: [""; COLUMNS.len()],
        };
        for (column, cell) in text.split('\t').enumerate() {
            if column < max_columns {
                row.cells[column] = cell;
            } else if !cell.is_empty() {
                return Err(row.error("too many columns"));
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

impl MappingSet {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Parse the contents of a mapping file. See the [module documentation](self) for the format.
    pub fn parse_tsv(input: &str) -> Result<Self> {
        let mut rows = split_rows(input)?;
        // owners first, so that the order of rows in the file does not matter
        let rank = |row: &Row| match row.cells[0] {
            "class" => 0,
            "field" | "method" => 1,
            _ => 2,
        };
        rows.sort_by_key(rank);

        let mut set = MappingSet::default();
        let mut cs2_targets = BTreeSet::new();
        for row in &rows {
            set.add_row(row, &mut cs2_targets)?;
        }
        Ok(set)
    }

    fn add_row(
        &mut self,
        row: &Row,
        cs2_targets: &mut BTreeSet<(crate::MemberKey, u16)>,
    ) -> Result<()> {
        let name = row.cells[NAME].to_string();
        match row.cells[0] {
            "class" => {
                row.expect(&[CLASS, NAME], true, false)?;
                let class = ClassMapping {
                    mapped_name: name,
                    comment: row.comment(),
                    ..Default::default()
                };
                if self
                    .classes
                    .insert(row.cells[CLASS].to_string(), class)
                    .is_some()
                {
                    return Err(row.error(format!("class {} is mapped twice", row.cells[CLASS])));
                }
            }
            "field" => {
                row.expect(&[CLASS, MEMBER, DESC, NAME], true, true)?;
                let (mapped_name, target_class) = row.split_member_name_and_target()?;
                let field = FieldMapping {
                    mapped_name,
                    target_class,
                    comment: row.comment(),
                };
                let class = self.class_of(row)?;
                if class.fields.insert(row.member_key(), field).is_some() {
                    return Err(
                        row.error(format!("field {} is mapped twice", row.describe_member()))
                    );
                }
            }
            "method" => {
                row.expect(&[CLASS, MEMBER, DESC, NAME], true, true)?;
                let (mapped_name, target_class) = row.split_member_name_and_target()?;
                let method = MethodMapping {
                    mapped_name,
                    target_class,
                    comment: row.comment(),
                    ..Default::default()
                };
                let class = self.class_of(row)?;
                if class.methods.insert(row.member_key(), method).is_some() {
                    return Err(
                        row.error(format!("method {} is mapped twice", row.describe_member()))
                    );
                }
            }
            "param" => {
                row.expect(&[CLASS, MEMBER, DESC, SLOT, NAME], false, false)?;
                let slot: u16 = row.number(SLOT)?;
                if self.method_of(row)?.params.insert(slot, name).is_some() {
                    return Err(row.error(format!(
                        "parameter slot {slot} of {} is mapped twice",
                        row.describe_member()
                    )));
                }
            }
            "local" => {
                row.expect(&[CLASS, MEMBER, DESC, SLOT, START, NAME], false, false)?;
                let entry = LocalMapping {
                    slot: row.number(SLOT)?,
                    start: row.number(START)?,
                    mapped_name: name,
                };
                let method = self.method_of(row)?;
                if method
                    .local_entries
                    .iter()
                    .any(|e| e.slot == entry.slot && e.start == entry.start)
                {
                    return Err(row.error(format!(
                        "local slot {} start {} of {} is mapped twice",
                        entry.slot,
                        entry.start,
                        row.describe_member()
                    )));
                }
                let is_first = method
                    .local_entries
                    .iter()
                    .all(|e| e.slot != entry.slot || entry.start < e.start);
                if is_first {
                    method.locals.insert(entry.slot, entry.mapped_name.clone());
                }
                method.local_entries.push(entry);
            }
            "jni" => {
                row.expect(&[CLASS, MEMBER, DESC, NAME], true, false)?;
                let jni = row.jni_mapping()?;
                let class = self.class_of(row)?;
                if class.jni.insert(row.member_key(), jni).is_some() {
                    return Err(row.error(format!(
                        "jni binding of {} is given twice",
                        row.describe_member()
                    )));
                }
            }
            kind @ ("sync" | "maybe_async") => {
                row.expect(&[CLASS, MEMBER, DESC], true, false)?;
                if !row.cells[DESC].starts_with('(') {
                    return Err(row.error(format!(
                        "{kind} row {} is not a method",
                        row.describe_member()
                    )));
                }
                let comment = row.comment();
                let class = self.classes.entry(row.cells[CLASS].to_owned()).or_default();
                let key = row.member_key();
                let (rows, other) = if kind == "sync" {
                    (&mut class.sync, &class.maybe_async)
                } else {
                    (&mut class.maybe_async, &class.sync)
                };
                if other.contains_key(&key) {
                    return Err(row.error(format!(
                        "{} has conflicting sync and maybe_async rows",
                        row.describe_member()
                    )));
                }
                if rows.insert(key, comment).is_some() {
                    return Err(
                        row.error(format!("{} is marked {kind} twice", row.describe_member()))
                    );
                }
            }
            "cs2" => {
                row.expect(&[CLASS, MEMBER, DESC, SLOT, NAME], true, false)?;
                if lazarus_classfile::parse_method_descriptor(row.cells[DESC]).is_err() {
                    return Err(row.error(format!(
                        "cs2 row {} needs a valid method descriptor",
                        row.describe_member()
                    )));
                }
                let source: u16 = row.number(SLOT)?;
                let opcode: u16 = row.number(NAME)?;
                let (member, desc) = row.member_key();
                let key = (row.cells[CLASS].to_owned(), member, desc);
                let opcodes = self.cs2.entry(key.clone()).or_default();
                if opcodes.contains_key(&source) {
                    return Err(row.error(format!(
                        "cs2 source opcode {source} is given twice for {}",
                        row.describe_member()
                    )));
                }
                if !cs2_targets.insert((key, opcode)) {
                    return Err(row.error(format!(
                        "cs2 target opcode {opcode} is given twice for {}",
                        row.describe_member()
                    )));
                }
                opcodes.insert(
                    source,
                    Cs2Opcode {
                        opcode,
                        comment: row.comment(),
                    },
                );
            }
            "applet" => {
                row.expect(&[NAME], true, false)?;
                let (name, value) = match name.split_once('=') {
                    Some((name, value)) => (name.to_string(), Some(value.to_string())),
                    None => (name, None),
                };
                if name.is_empty() {
                    return Err(row.error("`applet` row needs a parameter name"));
                }
                let param = AppletParam {
                    value,
                    comment: row.comment(),
                };
                if self.applet.insert(name.clone(), param).is_some() {
                    return Err(row.error(format!("applet parameter {name} is given twice")));
                }
            }
            other => return Err(row.error(format!("unknown kind {other:?}"))),
        }
        Ok(())
    }

    fn class_of(&mut self, row: &Row) -> Result<&mut ClassMapping> {
        self.classes
            .get_mut(row.cells[CLASS])
            .filter(|cm| !cm.mapped_name.is_empty())
            .ok_or_else(|| row.error(format!("there is no `class` row for {}", row.cells[CLASS])))
    }

    fn method_of(&mut self, row: &Row) -> Result<&mut MethodMapping> {
        self.classes
            .get_mut(row.cells[CLASS])
            .and_then(|class| class.methods.get_mut(&row.member_key()))
            .ok_or_else(|| {
                row.error(format!(
                    "there is no `method` row for {}",
                    row.describe_member()
                ))
            })
    }

    /// The contents of a mapping file. See the [module documentation](self) for the format.
    pub fn to_tsv(&self) -> String {
        let mut out = String::from(TSV_HEADER);
        out.push('\n');
        let mut push = |cells: [&str; 8]| {
            out.push_str(&cells.join("\t"));
            out.push('\n');
        };
        let escaped =
            |comment: &Option<String>| comment.as_deref().map(escape_cell).unwrap_or_default();

        for (class, cm) in &self.classes {
            let comment = escaped(&cm.comment);
            if !cm.mapped_name.is_empty() {
                push(["class", class, "", "", "", "", &cm.mapped_name, &comment]);
            }
            for ((field, desc), fm) in &cm.fields {
                let comment = escaped(&fm.comment);
                let display_name = match &fm.target_class {
                    Some(t) if !t.is_empty() => format!("{t}.{}", fm.mapped_name),
                    _ => fm.mapped_name.clone(),
                };
                push(["field", class, field, desc, "", "", &display_name, &comment]);
            }
            for ((method, desc), mm) in &cm.methods {
                let comment = escaped(&mm.comment);
                let display_name = match &mm.target_class {
                    Some(t) if !t.is_empty() => format!("{t}.{}", mm.mapped_name),
                    _ => mm.mapped_name.clone(),
                };
                push([
                    "method",
                    class,
                    method,
                    desc,
                    "",
                    "",
                    &display_name,
                    &comment,
                ]);
                for (slot, name) in &mm.params {
                    let slot = slot.to_string();
                    push(["param", class, method, desc, &slot, "", name, ""]);
                }
                if mm.local_entries.is_empty() {
                    for (slot, name) in &mm.locals {
                        let slot = slot.to_string();
                        push(["local", class, method, desc, &slot, "0", name, ""]);
                    }
                } else {
                    for e in &mm.local_entries {
                        let (slot, start) = (e.slot.to_string(), e.start.to_string());
                        push([
                            "local",
                            class,
                            method,
                            desc,
                            &slot,
                            &start,
                            &e.mapped_name,
                            "",
                        ]);
                    }
                }
            }
            for ((member, desc), jm) in &cm.jni {
                let comment = escaped(&jm.comment);
                let name = format!("{}:{}", jm.library, jm.target);
                push(["jni", class, member, desc, "", "", &name, &comment]);
            }
            for ((member, desc), comment) in &cm.sync {
                let comment = escaped(comment);
                push(["sync", class, member, desc, "", "", "", &comment]);
            }
            for ((member, desc), comment) in &cm.maybe_async {
                let comment = escaped(comment);
                push(["maybe_async", class, member, desc, "", "", "", &comment]);
            }
        }
        for ((class, member, desc), opcodes) in &self.cs2 {
            for (source, target) in opcodes {
                let comment = escaped(&target.comment);
                push([
                    "cs2",
                    class,
                    member,
                    desc,
                    &source.to_string(),
                    "",
                    &target.opcode.to_string(),
                    &comment,
                ]);
            }
        }
        for (name, param) in &self.applet {
            let comment = escaped(&param.comment);
            let cell = match &param.value {
                Some(value) => format!("{name}={value}"),
                None => name.clone(),
            };
            push(["applet", "", "", "", "", "", &cell, &comment]);
        }

        out
    }
}

fn escape_cell(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn unescape_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cs2_rows_round_trip_in_method_and_source_order() {
        let rows = "cs2\twc\tn\t(I)[Lrc;\t809\t\t66\tconstant\\tvalue\\nline\\\\end\n\
                    cs2\twc\tn\t(I)[Lrc;\t66\t\t809\t\n\
                    cs2\twc\tn\t()[Lrc;\t809\t\t66\t\n\
                    cs2\twc\tm\t(I)[Lrc;\t0\t\t65535\t\n\
                    cs2\twc\tm\t(I)[Lrc;\t65535\t\t0\t\n";
        let expected = format!(
            "{TSV_HEADER}\n\
             cs2\twc\tm\t(I)[Lrc;\t0\t\t65535\t\n\
             cs2\twc\tm\t(I)[Lrc;\t65535\t\t0\t\n\
             cs2\twc\tn\t()[Lrc;\t809\t\t66\t\n\
             cs2\twc\tn\t(I)[Lrc;\t66\t\t809\t\n\
             cs2\twc\tn\t(I)[Lrc;\t809\t\t66\tconstant\\tvalue\\nline\\\\end\n"
        );
        for header in [TSV_HEADER, TSV_HEADER_WITH_TARGET] {
            let set = MappingSet::parse_tsv(&format!("{header}\n{rows}")).unwrap();
            assert!(set.classes.is_empty());
            let table = &set.cs2[&("wc".into(), "n".into(), "(I)[Lrc;".into())];
            assert_eq!(table[&809].opcode, 66);
            assert_eq!(
                table[&809].comment.as_deref(),
                Some("constant\tvalue\nline\\end")
            );
            assert_eq!(table[&66].comment, None);
            assert_eq!(set.to_tsv(), expected);
            assert_eq!(MappingSet::parse_tsv(&set.to_tsv()).unwrap().cs2, set.cs2);
        }
    }

    #[test]
    fn cs2_rows_reject_malformed_cells_and_duplicate_opcodes() {
        let first = "cs2\twc\tn\t(I)[Lrc;\t809\t\t66\t";
        for bad in [
            "cs2\t\tn\t(I)[Lrc;\t1\t\t2",
            "cs2\twc\t\t(I)[Lrc;\t1\t\t2",
            "cs2\twc\tn\t\t1\t\t2",
            "cs2\twc\tn\tI\t1\t\t2",
            "cs2\twc\tn\t(I)\t1\t\t2",
            "cs2\twc\tn\t(I)[Lrc;\t\t\t2",
            "cs2\twc\tn\t(I)[Lrc;\t1\t\t",
            "cs2\twc\tn\t(I)[Lrc;\t-1\t\t2",
            "cs2\twc\tn\t(I)[Lrc;\t65536\t\t2",
            "cs2\twc\tn\t(I)[Lrc;\t1\t\tbad",
            "cs2\twc\tn\t(I)[Lrc;\t1\t\t65536",
            "cs2\twc\tn\t(I)[Lrc;\t1\t0\t2",
            "cs2\twc\tn\t(I)[Lrc;\t1\t\t2\t\tother",
            "cs2\twc\tn\t(I)[Lrc;\t809\t\t1",
            "cs2\twc\tn\t(I)[Lrc;\t1\t\t66",
            first,
        ] {
            let text = format!("{TSV_HEADER_WITH_TARGET}\n{first}\n{bad}\n");
            assert!(
                matches!(
                    MappingSet::parse_tsv(&text),
                    Err(MappingError::MalformedLine { line: 3, .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn jni_rows_round_trip() {
        let text = format!(
            "{TSV_HEADER}\n\
             class\ti\t\t\t\t\tModel\t\n\
             jni\ti\tB\t(JIZ)V\t\t\tsw3d:Model.transformPieces\t\n\
             jni\ti\tWA\t(S)Z\t\t\tsw3d:askForTexture(S)Z\tcalled back\n\
             jni\ti\tid\tJ\t\t\tsw3d:nativeid:J\t\n"
        );
        let set = MappingSet::parse_tsv(&text).unwrap();
        let jni = &set.classes["i"].jni;
        assert_eq!(
            jni[&("B".into(), "(JIZ)V".into())].target,
            "Model.transformPieces"
        );
        assert_eq!(
            jni[&("WA".into(), "(S)Z".into())].comment.as_deref(),
            Some("called back")
        );
        assert_eq!(jni[&("id".into(), "J".into())].target, "nativeid:J");
        let again = MappingSet::parse_tsv(&set.to_tsv()).unwrap();
        assert_eq!(again.classes["i"].jni, set.classes["i"].jni);
    }

    #[test]
    fn jni_rows_are_checked() {
        for bad in [
            "Model.transformPieces",
            "sw3d:transformPieces",
            "sw3d:",
            "sw3d:a.b.c",
        ] {
            let text = format!(
                "{TSV_HEADER}\nclass\ti\t\t\t\t\tModel\t\njni\ti\tB\t(JIZ)V\t\t\t{bad}\t\n"
            );
            assert!(MappingSet::parse_tsv(&text).is_err(), "{bad}");
        }
        let field = format!(
            "{TSV_HEADER}\nclass\ti\t\t\t\t\tModel\t\njni\ti\tid\tJ\t\t\tsw3d:Model.id\t\n"
        );
        assert!(MappingSet::parse_tsv(&field).is_err());
        let orphan = format!("{TSV_HEADER}\njni\ti\tB\t(JIZ)V\t\t\tsw3d:Model.transformPieces\t\n");
        assert!(MappingSet::parse_tsv(&orphan).is_err());
    }

    #[test]
    fn sync_rows_round_trip_and_are_checked() {
        let text = format!(
            "{TSV_HEADER}\nclass\tvl\t\t\t\t\tModelLitImpl\t\n\
             sync\tvl\tf\t()V\t\t\t\tone render thread in the browser\n\
             sync\tvl\tg\t()V\t\t\t\t\n\
             maybe_async\tvl\th\t(I)I\t\t\t\topcode dispatch\n"
        );
        let set = MappingSet::parse_tsv(&text).unwrap();
        let sync = &set.classes["vl"].sync;
        assert_eq!(
            sync[&("f".into(), "()V".into())].as_deref(),
            Some("one render thread in the browser")
        );
        assert_eq!(sync[&("g".into(), "()V".into())], None);
        let again = MappingSet::parse_tsv(&set.to_tsv()).unwrap();
        assert_eq!(again.classes["vl"].sync, set.classes["vl"].sync);
        assert_eq!(
            again.classes["vl"].maybe_async[&("h".into(), "(I)I".into())].as_deref(),
            Some("opcode dispatch")
        );

        let class = format!("{TSV_HEADER}\nclass\tvl\t\t\t\t\tModelLitImpl\t\n");
        for bad in [
            "sync\tvl\tf\t()V\t\t\tlockForSkin\t",
            "sync\tvl\tf\tI\t\t\t\t",
            "sync\tvl\tf\t()V\t\t\t\t\nsync\tvl\tf\t()V\t\t\t\t",
            "sync\tvl\t\t()V\t\t\t\t",
            "maybe_async\tvl\tf\t()V\t\t\t\t\nmaybe_async\tvl\tf\t()V\t\t\t\t",
            "sync\tvl\tf\t()V\t\t\t\t\nmaybe_async\tvl\tf\t()V\t\t\t\t",
            "maybe_async\tvl\tf\t()V\t\t\t\t\nsync\tvl\tf\t()V\t\t\t\t",
        ] {
            assert!(
                MappingSet::parse_tsv(&format!("{class}{bad}\n")).is_err(),
                "{bad}"
            );
        }
        let unnamed =
            format!("{TSV_HEADER}\nsync\tvl\tf\t()V\t\t\t\t\nmaybe_async\tvl\th\t(I)I\t\t\t\t\n");
        let set = MappingSet::parse_tsv(&unnamed).unwrap();
        assert!(set.classes["vl"].mapped_name.is_empty());
        assert_eq!(set.to_tsv(), unnamed);
    }
}
