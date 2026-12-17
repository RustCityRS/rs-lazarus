//! Compiles lazarus IR to a WasmGC module (see the library).
//!
//! ```text
//! lazarus-wasm <ir.json> -o <out.wasm> (--all | --root <class>...) [--checks trap|explicit]
//! lazarus-wasm --dis <module.wasm> <offset> [count]
//! ```
//!
//! Beside the module, `<out.wasm>.json` holds its meta (literals, class ids, import and export
//! names) for the glue.

mod dis;

use std::path::PathBuf;

use lazarus_wasm::{CompileOptions, compile};

fn main() {
    // deep IR (long expression chains): parse and compile on a big stack
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run)
        .expect("spawn")
        .join()
        .expect("compile");
}

fn run() {
    let mut args = std::env::args().skip(1);
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut roots: Vec<String> = Vec::new();
    let mut all = false;
    let mut explicit = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dis" => {
                let path = args.next().expect("--dis <module> <offset>");
                let off = args.next().expect("offset");
                let off = usize::from_str_radix(
                    off.trim_start_matches("0x"),
                    if off.starts_with("0x") { 16 } else { 10 },
                )
                .expect("offset");
                let around = args.next().map(|n| n.parse().expect("count")).unwrap_or(40);
                dis::run(&path, off, around);
                return;
            }
            "-o" => output = args.next().map(PathBuf::from),
            "--root" => roots.push(args.next().expect("--root needs a class")),
            "--all" => all = true,
            "--checks" => {
                explicit = match args.next().as_deref() {
                    Some("explicit") => true,
                    Some("trap") => false,
                    other => panic!("--checks takes trap or explicit, not {other:?}"),
                }
            }
            _ => input = Some(PathBuf::from(a)),
        }
    }
    let input = input.expect("an IR file");
    let output = output.expect("-o <out.wasm>");

    let text = std::fs::read_to_string(&input).expect("read IR");
    let out = compile(
        &text,
        &CompileOptions {
            all,
            roots,
            explicit_checks: explicit,
        },
    );
    for line in &out.log {
        eprintln!("{line}");
    }
    let mut meta_path = output.clone().into_os_string();
    meta_path.push(".json");
    std::fs::write(&meta_path, &out.meta).expect("write meta");
    std::fs::write(&output, &out.wasm).expect("write module");
    if let Some(e) = out.error {
        eprintln!(
            "invalid module (written anyway to {}): {e}",
            output.display()
        );
        std::process::exit(1);
    }
    eprintln!("wrote {}", output.display());
}
