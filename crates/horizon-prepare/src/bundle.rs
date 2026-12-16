//! Resources prepared on one computer, played on a device that can't prepare them: a phone runs
//! no Java, so the vanilla exporters can't run there (#1750). `horizon-prepare bundle` packs a
//! prepared folder into one zip, `horizon-resources-<version>.zip`; the player copies that file
//! to the phone, and the game imports it into its own storage at the next start
//! (docs/mobile-resources.md).
//!
//! The bundle is the player's own resources moved between their own devices: Horizon never
//! publishes one. Its first member, `horizon-bundle.json`, names the Minecraft version, the
//! layout (`SCHEMA`) and the preparer's `OUTPUT_VERSION`, and lists every file with its size, so
//! an import refuses a bundle another Horizon release made and notices a copy cut short. Each
//! member's CRC is checked as it is read.

use crate::pyjson::{self, Value};
use crate::{check_prepared, missing_extras, Log, Progress, OUTPUT_VERSION, SCHEMA};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The bundle's first member: what it holds.
pub const INDEX: &str = "horizon-bundle.json";

/// The bundle's own layout (the index and the zip around it), apart from the resources' `SCHEMA`.
pub const FORMAT: i64 = 1;

/// What a bundle's file name starts with; the game looks for these in its import folder.
pub const PREFIX: &str = "horizon-resources-";

/// `horizon-resources-<minecraft>.zip`, the name `bundle` gives by default.
pub fn file_name(minecraft: &str) -> String {
    format!("{PREFIX}{minecraft}.zip")
}

/// What `pack` wrote.
#[derive(Debug, PartialEq, Eq)]
pub struct Packed {
    pub files: usize,
    pub bytes: u64,
}

/// Packs the prepared resources at `resources` (for `minecraft`) into the bundle `out`. Refuses
/// resources that are not prepared or not current for this preparer, as a phone would refuse
/// them; extras the preparation left out (the sounds...) are only reported, since the game plays
/// without them. The file appears whole or not at all: it is written beside `out` and renamed.
pub fn pack(resources: &Path, minecraft: &str, out: &Path, log: Log) -> Result<Packed, String> {
    let lacking = check_prepared(resources, minecraft)?;
    if !lacking.is_empty() {
        return Err(format!(
            "{} can't be bundled: {}",
            resources.display(),
            lacking.join("; ")
        ));
    }
    for (command, what) in missing_extras(resources) {
        log(&format!(
            "{what} missing: the bundle plays without them (horizon-prepare {command} adds them)"
        ));
    }
    let absolute = |p: &Path| std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()));
    if absolute(out)?.starts_with(absolute(resources)?) {
        return Err(format!(
            "{} is inside the resources it would bundle; write it elsewhere",
            out.display()
        ));
    }
    let mut files = Vec::new();
    list_files(resources, "", &mut files)?;
    files.sort();
    let mut sizes = Vec::with_capacity(files.len());
    for name in &files {
        let path = resources.join(name);
        let size = fs::metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        sizes.push(size);
    }
    let index = Value::Object(vec![
        ("format".into(), int(FORMAT)),
        ("minecraft".into(), Value::str(minecraft)),
        ("schema".into(), int(SCHEMA)),
        ("output_version".into(), int(i64::from(OUTPUT_VERSION))),
        (
            "files".into(),
            Value::Array(
                files
                    .iter()
                    .zip(&sizes)
                    .map(|(name, size)| {
                        Value::Array(vec![Value::str(name.as_str()), int_u64(*size)])
                    })
                    .collect(),
            ),
        ),
    ]);

    let part = part_path(out);
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file = fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", part.display());
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(false);
    let stored = deflated.compression_method(zip::CompressionMethod::Stored);
    zip.start_file(INDEX, deflated).map_err(|e| at(&e))?;
    zip.write_all(pyjson::dumps(&index, &pyjson::COMPACT).as_bytes())
        .map_err(|e| at(&e))?;
    let total: u64 = sizes.iter().sum();
    let mut written = 0u64;
    let mut reported = 0;
    for (name, size) in files.iter().zip(&sizes) {
        let options = match already_compressed(name) {
            true => stored,
            false => deflated,
        }
        .large_file(*size >= u64::from(u32::MAX));
        zip.start_file(name.as_str(), options).map_err(|e| at(&e))?;
        let path = resources.join(name);
        let mut source = fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let copied =
            std::io::copy(&mut source, &mut zip).map_err(|e| format!("{}: {e}", path.display()))?;
        if copied != *size {
            return Err(format!(
                "{} changed while it was bundled; bundle again",
                path.display()
            ));
        }
        written += size;
        let tenth = (written * 10).checked_div(total).unwrap_or(10);
        if tenth > reported {
            reported = tenth;
            log(&format!("Bundled {}%", tenth * 10));
        }
    }
    zip.finish()
        .map_err(|e| at(&e))?
        .into_inner()
        .map_err(|e| at(&e.error()))?
        .sync_all()
        .map_err(|e| at(&e))?;
    fs::rename(&part, out).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Packed {
        files: files.len(),
        bytes: total,
    })
}

/// Imports the bundle at `bundle` into `parent/<minecraft>`, the folder the game then plays
/// from, replacing what an earlier import put there only once the new one is whole and checked.
/// `minecraft` is the version this game plays: a bundle for another version, or from a preparer
/// of another `SCHEMA` or `OUTPUT_VERSION`, is refused before anything is written.
pub fn import(
    bundle: &Path,
    parent: &Path,
    minecraft: &str,
    log: Log,
    progress: Progress,
) -> Result<PathBuf, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", bundle.display());
    let mut zip = crate::open_zip(bundle)?;
    let index = match zip.by_name(INDEX) {
        Ok(mut member) => {
            let mut text = String::new();
            member.read_to_string(&mut text).map_err(|e| at(&e))?;
            pyjson::loads(&text).map_err(|e| at(&e))?
        }
        Err(_) => {
            return Err(format!(
                "{} is not a Horizon resource bundle (no {INDEX}): make one with horizon-prepare bundle",
                bundle.display()
            ))
        }
    };
    let mut expected = read_index(&index, minecraft).map_err(|e| at(&e))?;
    let total: u64 = expected.values().sum();

    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let staging = parent.join(format!(".{minecraft}.importing"));
    let replaced = parent.join(format!(".{minecraft}.replaced"));
    for stale in [&staging, &replaced] {
        remove_dir(stale)?;
    }
    log(&format!(
        "Importing {} files from {}",
        expected.len(),
        bundle.display()
    ));
    let mut done = 0u64;
    for i in 0..zip.len() {
        let mut member = zip.by_index(i).map_err(|e| at(&e))?;
        let name = member.name().map_err(|e| at(&e))?.into_owned();
        if name == INDEX || member.is_dir() {
            continue;
        }
        let Some(size) = expected.remove(&name) else {
            return Err(at(&format!(
                "{name} is not in its index (twice, or added after bundling)"
            )));
        };
        let target = staging.join(crate::member_path(&name, &format!("unsafe member {name}"))?);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut file =
            fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        // Reading to the end checks the member's CRC.
        let copied =
            std::io::copy(&mut member, &mut file).map_err(|e| at(&format!("{name}: {e}")))?;
        if copied != size {
            return Err(at(&format!(
                "{name} holds {copied} bytes, its index says {size}"
            )));
        }
        done += size;
        if total > 0 {
            progress(done as f32 / total as f32);
        }
    }
    if !expected.is_empty() {
        let _ = remove_dir(&staging);
        return Err(at(&format!(
            "{} files are missing (first: {}); copy the bundle again, it may have been cut short",
            expected.len(),
            expected.keys().next().map_or("", String::as_str)
        )));
    }
    let lacking = check_prepared(&staging, minecraft)?;
    if !lacking.is_empty() {
        let _ = remove_dir(&staging);
        return Err(at(&lacking.join("; ")));
    }
    let target = parent.join(minecraft);
    if target.exists() {
        fs::rename(&target, &replaced).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    fs::rename(&staging, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    remove_dir(&replaced)?;
    progress(1.0);
    log(&format!("Imported the resources into {}", target.display()));
    Ok(target)
}

/// The newest bundle in `inbox` (by its file's time), if any: a file named `horizon-resources-*.zip`,
/// so a resource pack or a world's zip beside it is never taken for one.
pub fn find(inbox: &Path) -> Option<PathBuf> {
    fs::read_dir(inbox)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(PREFIX) && name.ends_with(".zip")
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((meta.modified().ok(), entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

/// What a device that can't prepare does at start: imports the newest bundle in `inbox` into
/// `parent/<minecraft>` and deletes the bundle, as a phone has little room for a second copy.
/// Ok(None) when there is no bundle; a refused bundle stays where it is, with the error.
pub fn import_pending(
    inbox: &Path,
    parent: &Path,
    minecraft: &str,
    log: Log,
    progress: Progress,
) -> Result<Option<PathBuf>, String> {
    let Some(bundle) = find(inbox) else {
        return Ok(None);
    };
    let imported = import(&bundle, parent, minecraft, log, progress)?;
    if let Err(e) = fs::remove_file(&bundle) {
        log(&format!(
            "{}: imported, but not deleted: {e}",
            bundle.display()
        ));
    }
    Ok(Some(imported))
}

/// The index's files and their sizes, once its version, layout and output version are this
/// game's own.
fn read_index(index: &Value, minecraft: &str) -> Result<BTreeMap<String, u64>, String> {
    let int = |key: &str| index.get(key).and_then(Value::as_i64);
    let format = int("format").ok_or("its index has no format")?;
    if format > FORMAT {
        return Err(format!(
            "a newer Horizon made this bundle (format {format}, this one reads {FORMAT}): update Horizon"
        ));
    }
    let made_for = index.get("minecraft").and_then(Value::as_str);
    if made_for != Some(minecraft) {
        return Err(format!(
            "the bundle holds Minecraft {}, this Horizon plays {minecraft}: prepare and bundle with the same Horizon release on your computer",
            made_for.unwrap_or("unknown")
        ));
    }
    if int("schema") != Some(SCHEMA) || int("output_version") != Some(i64::from(OUTPUT_VERSION)) {
        return Err(format!(
            "another Horizon release prepared this bundle (layout {}, output {}; this one needs {SCHEMA}, {OUTPUT_VERSION}): prepare and bundle with the same Horizon release on your computer",
            int("schema").map_or("unknown".into(), |v| v.to_string()),
            int("output_version").map_or("unknown".into(), |v| v.to_string()),
        ));
    }
    let mut files = BTreeMap::new();
    for entry in index
        .get("files")
        .and_then(Value::as_array)
        .ok_or("its index has no file list")?
    {
        let (Some(name), Some(size)) = (
            entry.index(0).and_then(Value::as_str),
            entry.index(1).and_then(Value::as_i64),
        ) else {
            return Err("its index lists a file without a name or size".into());
        };
        let size = u64::try_from(size).map_err(|_| format!("{name} has a negative size"))?;
        if name == INDEX || files.insert(name.to_string(), size).is_some() {
            return Err(format!("its index lists {name} twice"));
        }
    }
    Ok(files)
}

/// Every regular file under `dir`, as `/`-separated paths below the folder `prefix` names.
fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("{}: not a UTF-8 name", entry.path().display()))?;
        let relative = format!("{prefix}{name}");
        // Followed, so a linked file is bundled as the file it links to.
        let meta =
            fs::metadata(entry.path()).map_err(|e| format!("{}: {e}", entry.path().display()))?;
        if meta.is_dir() {
            list_files(&entry.path(), &format!("{relative}/"), out)?;
        } else if meta.is_file() {
            out.push(relative);
        }
    }
    Ok(())
}

/// Files whose contents are compressed already, stored as they are: deflating them again costs
/// time on both ends and saves almost nothing.
fn already_compressed(name: &str) -> bool {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "ogg" | "zip" | "jar" | "gz" | "nbt" | "mca"
    )
}

fn part_path(out: &Path) -> PathBuf {
    let mut name = out.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    out.with_file_name(name)
}

fn remove_dir(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", dir.display()))
        }
        _ => Ok(()),
    }
}

fn int(n: i64) -> Value {
    Value::Int(n.to_string())
}

fn int_u64(n: u64) -> Value {
    Value::Int(n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("horizon-bundle-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(path: &Path, data: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    /// A prepared folder for Minecraft 9.9 as the preparer leaves it: its manifest, its stamp and
    /// some files in nested folders.
    fn prepared(dir: &Path, texture: &[u8]) {
        file(
            &dir.join("horizon-resources.json"),
            format!(r#"{{"schema": {SCHEMA}, "minecraft": "9.9"}}"#).as_bytes(),
        );
        crate::check::write_stamp(dir).unwrap();
        file(
            &dir.join("assets/minecraft/textures/block/stone.png"),
            texture,
        );
        file(
            &dir.join("assets/minecraft/lang/en_us.json"),
            br#"{"a": "b"}"#,
        );
        file(&dir.join("facts.json"), &[b'x'; 10_000]);
    }

    fn quiet(_: &str) {}
    fn ignore(_: f32) {}

    fn read(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()
    }

    /// A bundle written member by member, to make the ones `pack` never writes.
    fn handmade(path: &Path, index: &str, members: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(INDEX, options).unwrap();
        zip.write_all(index.as_bytes()).unwrap();
        for (name, data) in members {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_bundle_imports_as_the_folder_it_was_made_from_and_replaces_an_earlier_import() {
        let dir = folder("roundtrip");
        let desktop = dir.join("desktop");
        prepared(&desktop, b"new stone");
        let phone = dir.join("phone/resources");
        prepared(&phone.join("9.9"), b"old stone");
        file(
            &phone.join("9.9/assets/only-in-the-old-import.txt"),
            b"stale",
        );

        let bundle = dir.join(file_name("9.9"));
        let packed = pack(&desktop, "9.9", &bundle, &quiet).unwrap();
        assert_eq!(packed.files, 5);
        assert!(!part_path(&bundle).exists());
        let imported = import(&bundle, &phone, "9.9", &quiet, &ignore).unwrap();

        assert_eq!(imported, phone.join("9.9"));
        let mut theirs = Vec::new();
        list_files(&desktop, "", &mut theirs).unwrap();
        let mut ours = Vec::new();
        list_files(&imported, "", &mut ours).unwrap();
        theirs.sort();
        ours.sort();
        assert_eq!(ours, theirs);
        for name in &theirs {
            assert_eq!(
                read(&imported.join(name)),
                read(&desktop.join(name)),
                "{name}"
            );
        }
        assert_eq!(
            check_prepared(&imported, "9.9").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            fs::read_dir(&phone).unwrap().count(),
            1,
            "no staging or replaced folder is left"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_bundle_for_another_version_is_refused_and_the_earlier_import_kept() {
        let dir = folder("version");
        let desktop = dir.join("desktop");
        prepared(&desktop, b"stone");
        let bundle = dir.join("b.zip");
        pack(&desktop, "9.9", &bundle, &quiet).unwrap();
        let phone = dir.join("phone");
        prepared(&phone.join("10.0"), b"kept");

        let error = import(&bundle, &phone, "10.0", &quiet, &ignore).unwrap_err();
        assert!(error.contains("holds Minecraft 9.9"), "{error}");
        assert_eq!(
            read(&phone.join("10.0/assets/minecraft/textures/block/stone.png")),
            b"kept"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_bundle_missing_a_listed_file_is_refused_and_the_earlier_import_kept() {
        let dir = folder("short");
        let phone = dir.join("phone");
        prepared(&phone.join("9.9"), b"kept");
        let bundle = dir.join("b.zip");
        let manifest = format!(r#"{{"schema": {SCHEMA}, "minecraft": "9.9"}}"#);
        let index = format!(
            r#"{{"format": 1, "minecraft": "9.9", "schema": {SCHEMA}, "output_version": {OUTPUT_VERSION}, "files": [["horizon-resources.json", {}], ["facts.json", 3]]}}"#,
            manifest.len()
        );
        handmade(
            &bundle,
            &index,
            &[("horizon-resources.json", manifest.as_bytes())],
        );

        let error = import(&bundle, &phone, "9.9", &quiet, &ignore).unwrap_err();
        assert!(
            error.contains("1 files are missing (first: facts.json)"),
            "{error}"
        );
        assert_eq!(
            read(&phone.join("9.9/assets/minecraft/textures/block/stone.png")),
            b"kept"
        );
        assert!(!phone.join(".9.9.importing").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_member_outside_the_folder_is_refused() {
        let dir = folder("escape");
        let bundle = dir.join("b.zip");
        let index = format!(
            r#"{{"format": 1, "minecraft": "9.9", "schema": {SCHEMA}, "output_version": {OUTPUT_VERSION}, "files": [["../escaped.txt", 1]]}}"#
        );
        handmade(&bundle, &index, &[("../escaped.txt", b"x")]);

        let phone = dir.join("phone");
        assert!(import(&bundle, &phone, "9.9", &quiet, &ignore)
            .unwrap_err()
            .contains("unsafe member"));
        assert!(!phone.join("escaped.txt").exists() && !dir.join("escaped.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unprepared_resources_are_not_bundled() {
        let dir = folder("unprepared");
        file(&dir.join("res/facts.json"), b"{}");
        let error = pack(&dir.join("res"), "9.9", &dir.join("b.zip"), &quiet).unwrap_err();
        assert!(error.contains("is not prepared"), "{error}");
        assert!(!dir.join("b.zip").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pending_bundle_is_imported_then_deleted_and_other_zips_are_left_alone() {
        let dir = folder("pending");
        let desktop = dir.join("desktop");
        prepared(&desktop, b"stone");
        let game = dir.join("game");
        file(&game.join("my-pack.zip"), b"a resource pack");
        assert_eq!(
            import_pending(&game, &game.join("resources"), "9.9", &quiet, &ignore).unwrap(),
            None
        );
        pack(&desktop, "9.9", &game.join(file_name("9.9")), &quiet).unwrap();

        let imported =
            import_pending(&game, &game.join("resources"), "9.9", &quiet, &ignore).unwrap();
        assert_eq!(imported, Some(game.join("resources/9.9")));
        assert!(!game.join(file_name("9.9")).exists());
        assert!(game.join("my-pack.zip").exists());
        let _ = fs::remove_dir_all(dir);
    }
}
