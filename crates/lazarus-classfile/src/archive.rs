use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::classfile::ClassFile;
use crate::error::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedArchive {
    pub path: PathBuf,
    pub classes: Vec<ClassFile>,
    pub resources: Vec<String>,
    pub pack200_entries: Vec<String>,
    pub nested_jars: Vec<String>,
    pub native_libs: Vec<String>,
    pub parse_warnings: Vec<String>,
    /// When the archive was made: its newest entry's date, `YYYY-MM-DD` (none for a class file).
    pub built: Option<String>,
}

/// Read the non-class, non-`META-INF` entries a client can open with its class loader.
pub fn classpath_resources(path: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut resources = BTreeMap::new();
    if path.extension().is_some_and(|ext| ext == "class") {
        return Ok(resources);
    }
    let mut zip = ZipArchive::new(File::open(path)?)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".class")
            || lower == "meta-inf"
            || lower.starts_with("meta-inf/")
            || lower.starts_with("meta-inf\\")
            || lower.ends_with(".pack")
            || lower.ends_with(".pack.gz")
        {
            continue;
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes)?;
        resources.insert(name, bytes);
    }
    Ok(resources)
}

/// Load a JAR/ZIP archive or a single class file from disk.
pub fn load_archive(path: impl AsRef<Path>) -> Result<LoadedArchive> {
    let path = path.as_ref().to_path_buf();
    if path.extension().and_then(|e| e.to_str()) == Some("class") {
        let bytes = std::fs::read(&path)?;
        let cf = ClassFile::parse(&bytes)?;
        return Ok(LoadedArchive {
            path,
            classes: vec![cf],
            resources: Vec::new(),
            pack200_entries: Vec::new(),
            nested_jars: Vec::new(),
            native_libs: Vec::new(),
            parse_warnings: Vec::new(),
            built: None,
        });
    }

    let file = File::open(&path)?;
    let mut zip = ZipArchive::new(file)?;
    let mut classes = Vec::new();
    let mut resources = Vec::new();
    let mut pack200_entries = Vec::new();
    let mut nested_jars = Vec::new();
    let mut native_libs = Vec::new();
    let mut parse_warnings = Vec::new();
    let mut newest: Option<(u16, u8, u8, u8, u8, u8)> = None;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if let Some(t) = entry.last_modified() {
            let at = (
                t.year(),
                t.month(),
                t.day(),
                t.hour(),
                t.minute(),
                t.second(),
            );
            newest = newest.max(Some(at));
        }
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.to_string();
        let lower = name.to_ascii_lowercase();

        if lower.ends_with(".class") {
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut bytes)?;
            match ClassFile::parse(&bytes) {
                Ok(cf) => classes.push(cf),
                Err(err) => parse_warnings.push(format!("{name}: {err}")),
            }
        } else {
            if lower.ends_with(".pack")
                || lower.ends_with(".pack.gz")
                || lower.contains("inner.pack")
            {
                pack200_entries.push(name.clone());
            } else if lower.ends_with(".jar") {
                nested_jars.push(name.clone());
            } else if lower.ends_with(".dll")
                || lower.ends_with(".so")
                || lower.ends_with(".dylib")
                || lower.ends_with(".jnilib")
            {
                native_libs.push(name.clone());
            }
            resources.push(name);
        }
    }

    // Sort deterministically by internal class name
    classes.sort_by(|a, b| a.this_class.cmp(&b.this_class));

    Ok(LoadedArchive {
        path,
        classes,
        resources,
        pack200_entries,
        nested_jars,
        native_libs,
        parse_warnings,
        built: newest.map(|(y, m, d, ..)| format!("{y:04}-{m:02}-{d:02}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn classpath_resources_excludes_classes_and_meta_inf() {
        let tmp =
            std::env::temp_dir().join(format!("lazarus-archive-test-{}.jar", std::process::id()));
        {
            let file = File::create(&tmp).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
            zip.write_all(b"Manifest-Version: 1.0\r\n").unwrap();
            zip.start_file("META-INF/SIGN.SF", opts).unwrap();
            zip.write_all(b"sig").unwrap();
            zip.start_file("client.class", opts).unwrap();
            zip.write_all(&[0xCA, 0xFE, 0xBA, 0xBE]).unwrap();
            zip.start_file("inner.pack.gz", opts).unwrap();
            zip.write_all(&[0x1F, 0x8B]).unwrap();
            zip.start_file("candy_bar_middle.gif", opts).unwrap();
            zip.write_all(b"GIF89a").unwrap();
            zip.finish().unwrap();
        }

        let extracted = classpath_resources(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(extracted.len(), 1);
        assert_eq!(
            extracted.get("candy_bar_middle.gif").map(Vec::as_slice),
            Some(&b"GIF89a"[..])
        );
    }
}
