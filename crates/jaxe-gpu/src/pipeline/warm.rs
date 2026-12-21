//! Order hints only. No driver data, descriptors or executable code are imported.
use super::created::Prepared;
use std::collections::{HashMap, HashSet};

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

fn decode(text: &str) -> Option<Vec<&str>> {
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
