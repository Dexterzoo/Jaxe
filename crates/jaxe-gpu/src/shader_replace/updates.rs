//! User-supplied complete replacement packs. Never mutate the bundled copy.
use super::{Path, PathBuf, REFUSED, Relaxed, read};
use anyhow::{Context, Result, ensure};
use std::fs;

fn state(bin: &Path) -> Result<(String, String)> {
    let path = bin.join("shader-packs/active-v1");
    if !path.try_exists()? {
        return Ok(("bundled".into(), "bundled".into()));
    }
    let text = fs::read_to_string(path)?;
    let names: Vec<_> = text.lines().collect();
    ensure!(
        names.len() == 2
            && names
                .iter()
                .all(|n| *n == "bundled"
                    || (n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()))),
        "invalid pack selection"
    );
    Ok((names[0].into(), names[1].into()))
}
fn resolve(bin: &Path, name: &str) -> PathBuf {
    if name == "bundled" {
        bin.join("shader-replace")
    } else {
        bin.join("shader-packs").join(name)
    }
}

pub(super) fn selected(bin: &Path) -> Option<PathBuf> {
    let (active, _) = state(bin).ok()?;
    (active != "bundled")
        .then(|| resolve(bin, &active))
        .filter(|dir| dir.is_dir())
}

fn files(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root.join(rel))? {
        let entry = entry?;
        let path = rel.join(entry.file_name());
        let meta = entry.metadata()?;
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "links are not supported"
        );
        if meta.is_dir() {
            ensure!(
                path.components().count() <= 4,
                "unexpected shader directory depth"
            );
            files(root, &path, out)?;
        } else {
            ensure!(
                meta.is_file() && meta.len() <= 64 << 20 && out.len() < 4096,
                "invalid shader file"
            );
            ensure!(
                matches!(
                    path.extension().and_then(|v| v.to_str()),
                    Some("dxil" | "views" | "lit-v1" | "interface")
                ),
                "unexpected pack entry"
            );
            out.push(path);
        }
    }
    Ok(())
}

fn validate(root: &Path, bundle: &Path) -> Result<String> {
    let mut list = Vec::new();
    files(root, Path::new(""), &mut list)?;
    let mut required = Vec::new();
    files(bundle, Path::new(""), &mut required)?;
    // The guard is optional and its directory depends on the pack's own base DXIL.
    required.retain(|file| !file.starts_with(super::RAY_BINNING_DIR));
    ensure!(
        !required.is_empty() && required.iter().all(|f| list.contains(f)),
        "pack incomplete for this installation"
    );
    list.sort();
    let mut hash = blake3::Hasher::new();
    for file in list {
        let bytes = fs::read(root.join(&file))?;
        if file.extension().is_some_and(|ext| ext == "dxil") {
            ensure!(
                bytes.starts_with(b"DXBC")
                    && bytes.len() >= 32
                    && u32::from_le_bytes(bytes[24..28].try_into()?) as usize == bytes.len(),
                "invalid DXIL in {}",
                file.display()
            );
        }
        hash.update(file.as_os_str().as_encoded_bytes());
        hash.update(&[0]);
        hash.update(blake3::hash(&bytes).as_bytes());
    }
    let before = REFUSED.load(Relaxed);
    let (loaded, _) = read(root).map_err(anyhow::Error::msg)?;
    ensure!(
        !loaded.is_empty() && REFUSED.load(Relaxed) == before,
        "engine rejected replacement shaders"
    );
    Ok(hash.finalize().to_hex().to_string())
}

/// Install a trusted extracted folder, or restore the previous selection.
/// A failed staging operation never changes which pack the game reads.
pub fn update_pack(source: Option<&Path>) -> Result<String> {
    let exe = std::env::current_exe()?;
    let bin = exe.parent().context("missing executable directory")?;
    let bundle = bin.join("shader-replace");
    let store = bin.join("shader-packs");
    fs::create_dir_all(&store)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(store.join("update.lock"))?;
    lock.try_lock().context("another pack update is running")?;
    let (current, previous) = state(bin)?;
    let next = if let Some(source) = source {
        let mut list = Vec::new();
        files(source, Path::new(""), &mut list)?;
        let tmp = store.join(format!(".staging-{}", std::process::id()));
        fs::create_dir(&tmp)?;
        let result = (|| -> Result<String> {
            for file in list {
                let to = tmp.join(&file);
                fs::create_dir_all(to.parent().unwrap())?;
                fs::copy(source.join(file), to)?;
            }
            let name = validate(&tmp, &bundle)?;
            let target = store.join(&name);
            if target.exists() {
                ensure!(
                    validate(&target, &bundle)? == name,
                    "existing stored pack damaged"
                );
            } else {
                fs::rename(&tmp, target)?;
            }
            Ok(name)
        })();
        if tmp.is_dir() {
            let _ = fs::remove_dir_all(&tmp);
        }
        result?
    } else {
        ensure!(current != previous, "no previous shader pack");
        let digest = validate(&resolve(bin, &previous), &bundle)?;
        ensure!(
            previous == "bundled" || digest == previous,
            "previous pack damaged"
        );
        previous
    };
    if next != current {
        let tmp = store.join(format!(".selection-{}", std::process::id()));
        fs::write(&tmp, format!("{next}\n{current}\n"))?;
        fs::rename(tmp, store.join("active-v1"))?;
    }
    Ok(next)
}
