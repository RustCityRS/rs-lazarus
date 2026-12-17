//! `lazarus-wasm --dis <module.wasm> <byte offset> [instructions around]`: the instructions of the
//! function containing a byte offset (a trap's `wasm-function[N]:0x...`), around it, with call
//! targets named from the name section.

use std::collections::HashMap;

use wasmparser::{Name, Operator, Parser, Payload};

pub fn run(path: &str, offset: usize, around: usize) {
    let offset = offset as u64;
    let bytes = std::fs::read(path).expect("read module");
    let mut names: HashMap<u32, String> = HashMap::new();
    let mut imported = 0u32;
    let mut bodies = Vec::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        match payload.expect("parse") {
            Payload::ImportSection(r) => {
                for imp in r.into_imports() {
                    if matches!(imp.expect("import").ty, wasmparser::TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            Payload::CustomSection(c) if c.name() == "name" => {
                if let wasmparser::KnownCustom::Name(r) = c.as_known() {
                    for n in r {
                        if let Ok(Name::Function(map)) = n {
                            for nm in map {
                                let nm = nm.expect("name");
                                names.insert(nm.index, nm.name.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for (i, body) in bodies.iter().enumerate() {
        let range = body.range();
        if offset < range.start || offset >= range.end {
            continue;
        }
        let idx = imported + i as u32;
        println!(
            "function {idx} {}",
            names.get(&idx).map(String::as_str).unwrap_or("?")
        );
        let ops: Vec<(Operator, u64)> = body
            .get_operators_reader()
            .expect("operators")
            .into_iter_with_offsets()
            .map(|r| r.expect("operator"))
            .collect();
        let at = ops
            .iter()
            .position(|(_, o)| *o >= offset)
            .unwrap_or(ops.len() - 1);
        for (op, o) in &ops[at.saturating_sub(around)..(at + around / 2).min(ops.len())] {
            let mark = if *o == ops[at].1 { ">>" } else { "  " };
            let extra = match op {
                Operator::Call { function_index } => format!(
                    "  ; {}",
                    names.get(function_index).map(String::as_str).unwrap_or("?")
                ),
                _ => String::new(),
            };
            println!("{mark} 0x{o:x} {op:?}{extra}");
        }
        return;
    }
    println!("no function holds offset 0x{offset:x}");
}
