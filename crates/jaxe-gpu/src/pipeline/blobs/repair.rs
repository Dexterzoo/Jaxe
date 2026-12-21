//! Offline cache verification. Only canonical blob entries are candidates.
//! Keep invalid bytes alongside the entry so a rebuild can be undone.
use super::{HEADER, TAG};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

#[derive(Default, Debug)]
pub struct Repair {
    pub checked: usize,
    pub damaged: usize,
    pub isolated: usize,
    pub skipped: usize,
}

fn regular(path: &Path, directory: bool) -> io::Result<bool> {
    let m = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Ok(false);
        }
    }
    Ok(if directory { m.is_dir() } else { m.is_file() })
}

fn hex(name: &str, len: usize) -> bool {
    name.len() == len && name.bytes().all(|c| c.is_ascii_hexdigit())
}

fn valid(file: &mut fs::File) -> io::Result<bool> {
    let size = file.metadata()?.len();
    if size < HEADER as u64 {
        return Ok(false);
    }
    let mut h = [0; HEADER];
    file.read_exact(&mut h)?;
    if h[..8] != TAG[..] || h[8..16] != (size - HEADER as u64).to_le_bytes() {
        return Ok(false);
    }
    let mut digest = blake3::Hasher::new();
    digest.update_reader(file)?;
    Ok(h[16..] == digest.finalize().as_bytes()[..16])
}

fn check(path: &Path, apply: bool, result: &mut Repair) -> io::Result<()> {
    if !regular(path, false)? {
        result.skipped += 1;
        return Ok(());
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow other readers and the quarantine rename, never an in-place writer.
        options.share_mode(1 | 4);
    }
    let mut file = options.open(path)?;
    let good = valid(&mut file)?;
    result.checked += 1;
    if !good {
        result.damaged += 1;
        if apply {
            let backup = path.with_extension("damaged");
            if backup.symlink_metadata().is_ok() {
                result.skipped += 1;
                return Ok(());
            }
            fs::rename(path, backup)?;
            result.isolated += 1;
        }
    }
    Ok(())
}

pub fn repair_pipelines(dir: &Path, apply: bool) -> io::Result<Repair> {
    let mut result = Repair::default();
    if !regular(dir, true)? {
        return Err(io::Error::other("expected a local pipeline directory"));
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name == "blobs"
            || name == "blobs-pix"
            || name.strip_prefix("blobs-").is_some_and(|s| hex(s, 16)))
        {
            continue;
        }
        if !regular(&entry.path(), true)? {
            result.skipped += 1;
            continue;
        }
        for shard in fs::read_dir(entry.path())? {
            let shard = shard?;
            if !hex(&shard.file_name().to_string_lossy(), 2) {
                continue;
            }
            if !regular(&shard.path(), true)? {
                result.skipped += 1;
                continue;
            }
            for file in fs::read_dir(shard.path())? {
                let file = file?;
                if hex(&file.file_name().to_string_lossy(), 30)
                    && check(&file.path(), apply, &mut result).is_err()
                {
                    result.skipped += 1;
                }
            }
        }
    }
    Ok(result)
}

#[test]
fn quarantine_keeps_valid_neighbors_recipes_and_prior_backups() {
    let dir = std::env::temp_dir().join(format!("jaxe-repair-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let shard = dir.join("blobs/01");
    fs::create_dir_all(&shard).unwrap();
    let recipe = dir.join("created-pipelines.bin");
    fs::write(&recipe, b"recipe").unwrap();
    let good = shard.join("a".repeat(30));
    let bad = shard.join("b".repeat(30));
    let torn = shard.join("c".repeat(30));
    let bytes = [super::header(b"ok").as_slice(), b"ok"].concat();
    fs::write(&good, &bytes).unwrap();
    fs::write(&bad, [super::header(b"no").as_slice(), b"ok"].concat()).unwrap();
    fs::write(&torn, b"").unwrap();
    fs::write(torn.with_extension("damaged"), b"keep").unwrap();
    let preview = repair_pipelines(&dir, false).unwrap();
    assert_eq!(
        (preview.checked, preview.damaged, preview.isolated),
        (3, 2, 0)
    );
    let result = repair_pipelines(&dir, true).unwrap();
    assert_eq!(
        (
            result.checked,
            result.damaged,
            result.isolated,
            result.skipped
        ),
        (3, 2, 1, 1)
    );
    assert!(!bad.exists() && bad.with_extension("damaged").is_file() && torn.is_file());
    assert_eq!(fs::read(torn.with_extension("damaged")).unwrap(), b"keep");
    assert_eq!(fs::read(good).unwrap(), bytes);
    assert_eq!(fs::read(recipe).unwrap(), b"recipe");
    fs::remove_dir_all(dir).unwrap();
}
