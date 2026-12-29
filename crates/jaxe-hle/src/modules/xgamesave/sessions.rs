//! Session-only save routing. An existing container and every queued update
//! retain their original root. A switch opens a new, persistent working copy
//! so even an immediate autosave cannot overwrite the selected source.
use super::*;
use std::{
    fs,
    io::{self, Read, Write},
    sync::OnceLock,
};
type Result<T> = io::Result<T>;
const MAGIC: &[u8] = b"JAXESAVE01";
const MAX: usize = QUOTA as usize + (4 << 20);
#[derive(Default)]
struct Session {
    launch: Option<Provider>,
    copy: Option<Provider>,
    label: Option<String>,
    busy: bool,
    failed: bool,
    exported: bool,
}
fn session() -> std::sync::MutexGuard<'static, Session> {
    static STATE: OnceLock<Mutex<Session>> = OnceLock::new();
    STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
pub(super) fn register(p: &Provider) {
    session().launch.get_or_insert_with(|| p.clone());
}
impl Session {
    fn resolve(&self, p: &Provider) -> Provider {
        if self.launch.as_ref().is_some_and(|x| x.root == p.root) {
            if let Some(copy) = &self.copy {
                return copy.clone();
            }
        }
        p.clone()
    }
}
pub(super) fn active(p: &Provider) -> Provider {
    session().resolve(p)
}
pub(crate) fn label() -> Option<String> {
    let s = session();
    if s.busy {
        Some("…".into())
    } else if s.failed {
        Some("⚠".into())
    } else {
        s.label.clone()
    }
}
pub(crate) fn portable_label() -> Option<String> {
    if session().exported {
        return Some("✓".into());
    }
    label()
}
pub(crate) enum Action {
    Copy(String),
    Export,
    Restore,
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn require(b: bool) -> Result<()> {
    b.then_some(()).ok_or_else(invalid)
}
fn plain(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    require(fs::symlink_metadata(path)?.file_attributes() & 0x400 == 0)
}
fn directory(parent: &Path, component: &str) -> Result<PathBuf> {
    plain(parent)?;
    let dir = parent.join(component);
    if !dir.try_exists()? {
        fs::create_dir(&dir)?
    }
    plain(&dir)?;
    Ok(dir)
}
fn field(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    require(out.len() + 4 + bytes.len() <= MAX)?;
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
    Ok(())
}
fn pack(root: &Path, context: &str) -> Result<Vec<u8>> {
    plain(root)?;
    let _guard = settled();
    let mut buf = MAGIC.to_vec();
    field(&mut buf, context.as_bytes())?;
    // Only committed, complete versions. Never traverse a foreign tree to
    // restore files, and never run migration or pruning on the source.
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let dir = entry?.path();
        plain(&dir)?;
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            plain(&entry?.path())?;
        }
        let v = latest(&dir, false)?.ok_or_else(invalid)?;
        plain(&v.dir.join(MANIFEST))?;
        require(container_dir(root, &v.name) == dir)?;
        count += 1;
        require(count <= 4096 && v.blobs.len() <= 4096)?;
        for name in [&v.name, &v.display] {
            field(&mut buf, name.as_bytes())?;
        }
        buf.extend((v.blobs.len() as u32).to_le_bytes());
        for (i, name) in v.blobs.iter().enumerate() {
            field(&mut buf, name.as_bytes())?;
            let path = v.blob(i);
            plain(&path)?;
            let len = fs::metadata(&path)?.len();
            require(len <= QUOTA && buf.len() + 4 + len as usize <= MAX)?;
            buf.extend((len as u32).to_le_bytes());
            require(fs::File::open(path)?.take(len).read_to_end(&mut buf)? == len as usize)?;
        }
    }
    require(count > 0)?;
    buf.extend(blake3::hash(&buf).as_bytes());
    Ok(buf)
}
fn number(input: &mut &[u8]) -> Result<usize> {
    let mut n = [0; 4];
    input.read_exact(&mut n)?;
    Ok(u32::from_le_bytes(n) as usize)
}
fn bytes<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = number(input)?;
    input.split_off(..n).ok_or_else(invalid)
}
fn string<'a>(input: &mut &'a [u8]) -> Result<&'a str> {
    let s = std::str::from_utf8(bytes(input)?).map_err(|_| invalid())?;
    require(s.len() <= 4096 && !s.contains('\0'))?;
    Ok(s)
}
fn unpack(data: &[u8], context: &str, root: &Path) -> Result<()> {
    require((32..=MAX + 32).contains(&data.len()))?;
    let (body, digest) = data.split_at(data.len() - 32);
    require(blake3::hash(body).as_bytes() == digest)?;
    let mut input = body.strip_prefix(MAGIC).ok_or_else(invalid)?;
    require(string(&mut input)? == context)?;
    let mut slots = Vec::new();
    let mut total = 0;
    let mut names = std::collections::HashSet::new();
    while !input.is_empty() {
        let name = string(&mut input)?;
        let display = string(&mut input)?;
        let n = number(&mut input)?;
        require(valid_container(name) && names.insert(name) && slots.len() < 4096 && n <= 4096)?;
        let mut blobs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..n {
            let key = string(&mut input)?;
            require(!key.is_empty() && seen.insert(key))?;
            let data = bytes(&mut input)?;
            total += data.len() as u64;
            require(total <= QUOTA)?;
            blobs.push((key, Source::Data(data)));
        }
        slots.push((name, display, blobs));
    }
    require(!slots.is_empty())?;
    fs::create_dir(root)?;
    for (name, display, blobs) in slots {
        let dir = container_dir(root, name);
        fs::create_dir(&dir)?;
        commit(&dir, 1, name, display, &blobs)?;
    }
    Ok(())
}
fn run(action: Action, provider: Provider) -> Result<Option<(Provider, String)>> {
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?).join("jaxe");
    transfer(action, provider, &home, &runtime::title().storage)
}
fn transfer(
    action: Action,
    provider: Provider,
    home: &Path,
    storage: &Path,
) -> Result<Option<(Provider, String)>> {
    let profiles = directory(home, "save-identities")?;
    let portable = directory(home, "portable")?;
    let leaf = |p: &Path| {
        p.file_name()
            .and_then(|s| s.to_str())
            .map(str::to_owned)
            .ok_or_else(invalid)
    };
    let game = leaf(storage.parent().ok_or_else(invalid)?)?;
    let account = format!("{:016X}", xuser::XUID);
    let config = leaf(&provider.root)?;
    let context = format!("{game}/{account}/{config}");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| invalid())?
        .as_nanos();
    let data = match action {
        Action::Export => {
            let data = pack(&provider.root, &context)?;
            let temp = portable.join(format!("{stamp}.part"));
            let mut file = fs::File::create_new(&temp)?;
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(temp, portable.join(format!("{stamp}.jaxesave")))?;
            return Ok(None);
        }
        Action::Restore => {
            let source = fs::read_dir(&portable)?
                .filter_map(|x| x.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "jaxesave"))
                .filter_map(|p| Some((p.file_stem()?.to_str()?.parse::<u128>().ok()?, p)))
                .max()
                .map(|(_, p)| p)
                .ok_or_else(invalid)?;
            plain(&source)?;
            let mut data = Vec::new();
            fs::File::open(source)?
                .take(MAX as u64 + 33)
                .read_to_end(&mut data)?;
            data
        }
        Action::Copy(id) => {
            let mut root = if id == "default" {
                home.to_path_buf()
            } else {
                require(id.len() == 32 && id.bytes().all(|x| x.is_ascii_hexdigit()))?;
                profiles.join(id)
            };
            plain(&root)?;
            for part in ["data", &game, "saves", &account, &config] {
                root.push(part);
                plain(&root)?
            }
            pack(&root, &context)?
        }
    };
    let id = format!("{stamp:032x}");
    let folder = profiles.join(&id);
    fs::create_dir(&folder)?;
    let root = folder.join("data").join(game).join("saves").join(account);
    fs::create_dir_all(&root)?;
    let root = root.join(config);
    unpack(&data, &context, &root)?;
    let label = format!("Play {}", stamp / 1_000_000);
    // Publishing the profile name last keeps incomplete transfers out of the launcher.
    fs::File::create_new(folder.join("name.txt"))?.write_all(label.as_bytes())?;
    Ok(Some((
        Provider {
            root,
            startup: Default::default(),
        },
        label,
    )))
}
pub(crate) fn start(action: Action) {
    let provider = {
        let mut s = session();
        if s.busy {
            return;
        }
        let Some(p) = s.launch.as_ref() else {
            s.failed = true;
            return;
        };
        let p = s.resolve(p);
        s.failed = false;
        s.exported = false;
        s.busy = true;
        p
    };
    let task = std::thread::Builder::new()
        .name("save-transfer".into())
        .spawn(move || {
            let result = run(action, provider);
            let mut s = session();
            match result {
                Ok(Some((p, label))) => {
                    s.copy = Some(p);
                    s.label = Some(label);
                }
                Ok(None) => {
                    s.exported = true;
                    tracing::info!("portable save exported");
                }
                Err(e) => {
                    s.failed = true;
                    tracing::warn!(%e,"save transfer refused");
                }
            }
            s.busy = false;
        });
    if task.is_err() {
        let mut s = session();
        s.failed = true;
        s.busy = false;
    }
}

#[test]
fn restored_profile_routes_new_handles_and_keeps_old_handles_isolated() {
    let home = std::env::temp_dir().join(format!("jaxe-live-save-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let original = Provider::open(&home, None).unwrap();
    let slot = original.container("slot");
    commit(
        &slot.dir,
        1,
        "slot",
        "test",
        &[("blob", Source::Data(b"before"))],
    )
    .unwrap();
    let staged = slot.dir.join("v2.new");
    fs::create_dir(&staged).unwrap();
    let mut data = pack(&original.root, "test").unwrap();
    assert!(staged.is_dir());
    fs::remove_dir(staged).unwrap();
    let root = home.join("restored");
    assert!(unpack(&data, "other", &root).is_err());
    unpack(&data, "test", &root).unwrap();
    assert!(unpack(&data, "test", &root).is_err());
    data[16] ^= 1;
    assert!(unpack(&data, "test", &home.join("bad")).is_err());
    assert!(!home.join("bad").exists());
    let session = Session {
        launch: Some(original.clone()),
        copy: Some(Provider {
            root,
            startup: Default::default(),
        }),
        ..Default::default()
    };
    let new = session.resolve(&original).container("slot");
    assert_eq!(read(&new, None).unwrap()[0].1, b"before");
    commit(
        &new.dir,
        2,
        "slot",
        "test",
        &[("blob", Source::Data(b"after"))],
    )
    .unwrap();
    assert_eq!(read(&new, None).unwrap()[0].1, b"after");
    assert_eq!(read(&slot, None).unwrap()[0].1, b"before");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn export_restore_and_copy_publish_two_new_profiles_without_retargeting_launch() {
    let home = std::env::temp_dir().join(format!("jaxe-snapshot-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let game = home.join("data").join("fixture");
    let storage = game.join("storage");
    let p = Provider::open(&game.join("saves"), None).unwrap();
    let slot = p.container("slot");
    commit(
        &slot.dir,
        1,
        "slot",
        "test",
        &[("blob", Source::Data(b"test"))],
    )
    .unwrap();
    assert!(transfer(Action::Restore, p.clone(), &home, &storage).is_err());
    assert!(
        transfer(Action::Export, p.clone(), &home, &storage)
            .unwrap()
            .is_none()
    );
    commit(
        &slot.dir,
        2,
        "slot",
        "test",
        &[("blob", Source::Data(b"new"))],
    )
    .unwrap();
    let (a, _) = transfer(Action::Restore, p.clone(), &home, &storage)
        .unwrap()
        .unwrap();
    let (b, _) = transfer(Action::Copy("default".into()), p.clone(), &home, &storage)
        .unwrap()
        .unwrap();
    assert_ne!(a.root, b.root);
    assert_eq!(read(&a.container("slot"), None).unwrap()[0].1, b"test");
    assert_eq!(read(&b.container("slot"), None).unwrap()[0].1, b"new");
    assert_eq!(read(&slot, None).unwrap()[0].1, b"new");
    assert!(!home.join("save-identities/active.txt").exists());
    assert!(transfer(Action::Copy("..".into()), p, &home, &storage).is_err());
    fs::remove_dir_all(home).unwrap();
}
