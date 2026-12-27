//! Order hints only. No driver data, descriptors or executable code are imported.
use super::created::Prepared;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const LIMIT: usize = 2048;
const NAME: &str = "warm-order-v1.txt";
fn encode(keys: &[String]) -> String {
    let payload = keys.join("\n");
    format!(
        "JAXE-WARM-1 {}\n{}",
        blake3::hash(payload.as_bytes()).to_hex(),
        payload
    )
}

pub(super) fn decode(text: &str) -> Option<Vec<&str>> {
    if text.len() > LIMIT * 33 + 96 {
        return None;
    }
    let (header, payload) = text.split_once('\n')?;
    if header.strip_prefix("JAXE-WARM-1 ")? != blake3::hash(payload.as_bytes()).to_hex().as_str() {
        return None;
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for key in payload.split('\n') {
        if result.len() == LIMIT
            || key.len() != 32
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !seen.insert(key)
        {
            return None;
        }
        result.push(key);
    }
    Some(result)
}

fn apply(list: &mut [Prepared], text: &str) -> Option<HashSet<String>> {
    let order: HashMap<&str, usize> = decode(text)?
        .into_iter()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let found: HashSet<_> = list
        .iter()
        .filter(|p| order.contains_key(p.key.as_str()))
        .map(|p| p.key.clone())
        .collect();
    if found.len() != order.len() {
        return None;
    }
    list.sort_by_key(|p| order.get(p.key.as_str()).copied().unwrap_or(LIMIT));
    Some(found)
}

/// Select only keys resolved in this catalog. Replacements and hardware
/// changes still go through the ordinary compiler and driver cache checks.
pub(super) fn prioritize(list: &mut [Prepared], hot: &[String]) -> HashSet<String> {
    if std::env::var("JAXE_WARM_MANIFEST").as_deref() == Ok("0") {
        return HashSet::new();
    }
    let Some(dir) = super::blobs::dir() else {
        return HashSet::new();
    };
    let path = dir.join(NAME);
    let data = std::fs::metadata(&path)
        .ok()
        .filter(|m| m.len() <= (LIMIT * 33 + 96) as u64)
        .and_then(|_| std::fs::read_to_string(&path).ok());
    let ranked = data.as_deref().and_then(|s| apply(list, s));
    let live: HashSet<&str> = list.iter().map(|p| p.key.as_str()).collect();
    let mut seen = HashSet::new();
    let seed: Vec<_> = hot
        .iter()
        .filter(|key| live.contains(key.as_str()) && seen.insert(key.as_str()))
        .take(LIMIT)
        .cloned()
        .collect();
    if seed.is_empty() {
        return ranked.unwrap_or_default();
    }
    let next = encode(&seed);
    if data.as_deref() != Some(&next) {
        let tmp = dir.join(format!("{NAME}.{}.tmp", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, &next).and_then(|_| std::fs::rename(&tmp, &path)) {
            tracing::debug!(%e,"pipeline order could not be saved");
        }
    }
    tracing::info!(
        loaded = ranked.is_some(),
        entries = seed.len(),
        "pipeline warm manifest"
    );
    ranked.or_else(|| apply(list, &next)).unwrap_or_default()
}

// Keep the first-use manifest intact. This file is only a tie-breaker within
// its existing groups. It contains no blobs, paths, or driver data.
const RECENT: &str = "recent-order-v1.txt";
static HISTORY: Mutex<VecDeque<[u8; 32]>> = Mutex::new(VecDeque::new());
static DIRTY: AtomicBool = AtomicBool::new(false);

pub(super) fn recent_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("JAXE_RECENT_PIPELINES").is_ok_and(|v| v.trim() == "1")
            && std::env::var("JAXE_WARM_MANIFEST").as_deref() != Ok("0")
            && super::blobs::dir().is_some()
    })
}

pub(super) fn record_recent(last: &AtomicU64, key: &str, frame: u64) {
    // At most one sample per pipeline per 120 frames, including frame zero.
    let window = frame / 120 + 1;
    if last.load(Relaxed) >= window || last.fetch_max(window, Relaxed) >= window {
        return;
    }
    let Ok(bytes) = <[u8; 32]>::try_from(key.as_bytes()) else {
        return;
    };
    if bytes.iter().all(u8::is_ascii_hexdigit) {
        let mut history = HISTORY.lock().unwrap_or_else(|e| e.into_inner());
        if history.len() == LIMIT {
            history.pop_front();
        }
        history.push_back(bytes);
        DIRTY.store(true, Relaxed);
    }
}

pub(super) fn recent_waiting() -> bool {
    DIRTY.load(Relaxed)
}

fn newest(history: &VecDeque<[u8; 32]>) -> Vec<String> {
    let mut seen = HashSet::new();
    history
        .iter()
        .rev()
        .filter(|key| seen.insert(**key))
        .filter_map(|k| std::str::from_utf8(k).ok().map(str::to_owned))
        .collect()
}

fn write_recent(dir: &std::path::Path, keys: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = dir.join(format!("{RECENT}.{}.tmp", std::process::id()));
    let mut f = std::fs::File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(encode(keys).as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join(RECENT))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub(super) fn save_recent() {
    static WRITER: Mutex<()> = Mutex::new(());
    if !recent_waiting() {
        return;
    }
    let Some(dir) = super::blobs::dir() else {
        return;
    };
    let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    if !DIRTY.swap(false, Relaxed) {
        return;
    }
    let history = HISTORY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let keys = newest(&history);
    if let Err(error) = write_recent(dir, &keys) {
        DIRTY.store(true, Relaxed);
        tracing::warn!(%error, "recent pipeline hints could not be saved");
    } else {
        tracing::debug!(entries = keys.len(), "recent pipeline hints saved");
    }
}

fn apply_recent(
    list: &mut [Prepared],
    text: &str,
    ranked: &HashSet<String>,
    hot: &HashSet<String>,
    used: &HashSet<String>,
) -> Option<usize> {
    let order: HashMap<_, _> = decode(text)?
        .into_iter()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let live: HashSet<_> = list.iter().map(|p| p.key.as_str()).collect();
    if !order.keys().all(|key| live.contains(key)) {
        return None;
    }
    let group = |p: &Prepared| {
        (
            ranked.contains(&p.key),
            hot.contains(&p.key),
            used.contains(&p.key),
            matches!(p.shaders.as_slice(), [("compute", _)]),
        )
    };
    // Stable sort only contiguous peers. High-wait graphics still rank last
    // in the ordering pass and therefore have final say.
    for peers in list.chunk_by_mut(|a, b| group(a) == group(b)) {
        if peers.len() > 1 {
            peers.sort_by_cached_key(|p| order.get(p.key.as_str()).copied().unwrap_or(LIMIT));
        }
    }
    Some(order.len())
}

pub(super) fn prioritize_recent(
    list: &mut [Prepared],
    ranked: &HashSet<String>,
    hot: &HashSet<String>,
    used: &HashSet<String>,
) {
    if !recent_enabled() {
        return;
    }
    let Some(dir) = super::blobs::dir() else {
        return;
    };
    let path = dir.join(RECENT);
    let entries = path
        .metadata()
        .ok()
        .filter(|m| m.len() <= (LIMIT * 33 + 96) as u64)
        .and_then(|_| std::fs::read_to_string(path).ok())
        .and_then(|s| apply_recent(list, &s, ranked, hot, used));
    tracing::info!(?entries, "recent pipeline order (JAXE_RECENT_PIPELINES)");
}

#[test]
#[ignore = "isolated process and cache with JAXE_RECENT_PIPELINES=1"]
fn sampled_windows_survive_writer_flush_and_respect_manifest_disable() {
    let dir = std::env::temp_dir().join(format!("jaxe-window-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    super::blobs::use_pipeline_cache(dir.clone());
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    let mut list = [&a, &b].map(|key| Prepared {
        key: key.clone(),
        shaders: vec![],
        graphics: None,
    });
    let disabled = std::env::var("JAXE_WARM_MANIFEST").as_deref() == Ok("0")
        || !std::env::var("JAXE_RECENT_PIPELINES").is_ok_and(|val| val.trim() == "1");
    assert_eq!(recent_enabled(), !disabled);
    if recent_enabled() {
        let last = AtomicU64::new(0);
        record_recent(&last, &b, 0);
        record_recent(&last, &b, 119);
        assert_eq!(HISTORY.lock().unwrap().len(), 1);
        record_recent(&last, &b, 120);
        assert_eq!(HISTORY.lock().unwrap().len(), 2);
        assert!(recent_waiting());
    }
    super::blobs::save_created();
    assert!(!recent_waiting());
    let empty = HashSet::new();
    prioritize_recent(&mut list, &empty, &empty, &empty);
    assert_eq!(list[0].key, if disabled { a } else { b });
    if !disabled {
        std::fs::remove_file(dir.join(RECENT)).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn recent_order_keeps_priority_groups_and_falls_back_on_stale_input() {
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|v| v.repeat(32));
    let mut list = [&a, &b, &c, &d].map(|key| Prepared {
        key: key.clone(),
        shaders: vec![],
        graphics: None,
    });
    let groups = HashSet::from([a.clone()]);
    let used = HashSet::from([a.clone(), b.clone(), c.clone()]);
    let empty = HashSet::new();
    let history = VecDeque::from([[b'c'; 32], [b'd'; 32], [b'c'; 32]]);
    let keys = newest(&history);
    assert_eq!(keys, [c.clone(), d.clone()]);
    for bad in [encode(&[c.clone(), "e".repeat(32)]), "incomplete".into()] {
        assert_eq!(apply_recent(&mut list, &bad, &groups, &empty, &used), None);
        assert_eq!(list[1].key, b);
    }
    let dir = std::env::temp_dir().join(format!("jaxe-recent-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    write_recent(&dir, &[a.clone()]).unwrap();
    write_recent(&dir, &keys).unwrap();
    let text = std::fs::read_to_string(dir.join(RECENT)).unwrap();
    std::fs::remove_file(dir.join(RECENT)).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert_eq!(
        apply_recent(&mut list, &text, &groups, &empty, &used),
        Some(2)
    );
    assert_eq!(list.map(|p| p.key), [a, c, b, d]);
}

#[test]
fn rejects_stale_duplicate_truncated_and_damaged_orders_before_reordering() {
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    let record = |k: &String| Prepared {
        key: k.clone(),
        shaders: vec![],
        graphics: None,
    };
    let mut list = vec![record(&a), record(&b)];
    let valid = encode(&[b.clone(), a.clone()]);
    for bad in [
        encode(&["c".repeat(32)]),
        encode(&[a.clone(), a.clone()]),
        valid[1..].into(),
        format!("{valid}1"),
        encode(&["../bad".into()]),
    ] {
        assert!(apply(&mut list, &bad).is_none());
        assert_eq!(list[0].key, a);
    }
    assert_eq!(apply(&mut list, &valid).unwrap().len(), 2);
    assert_eq!(list[0].key, b);
}
