//! Diagnostic fingerprints only. No addresses, bytes or identities leave
//! the process. A history match never grants permission to skip a build.
use super::{Mutex, OnceLock, Recipe, gates};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

const WINDOW: usize = 16_384;
#[derive(Default)]
struct History {
    inputs: HashSet<u64>,
    recipes: HashSet<u64>,
    admissions: usize,
}

static HISTORY: OnceLock<Mutex<History>> = OnceLock::new();

pub(super) fn fingerprints(recipe: &Recipe) -> (u64, u64) {
    fn fingerprint(v: &impl Hash) -> u64 {
        let mut h = DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    }
    (fingerprint(&recipe.sources), fingerprint(recipe))
}

pub(super) fn remember((inputs, recipe): (u64, u64)) {
    let Ok(mut h) = HISTORY.get_or_init(Default::default).try_lock() else { return };
    if h.admissions == WINDOW {
        h.inputs.clear();
        h.recipes.clear();
        h.admissions = 0;
        gates::note(&gates::BLAS_HISTORY_RESET);
    }
    h.admissions += 1;
    h.inputs.insert(inputs);
    h.recipes.insert(recipe);
}

pub(super) fn miss((inputs, recipe): (u64, u64)) {
    let Some(history) = HISTORY.get() else { return };
    let Ok(h) = history.try_lock() else { return };
    if h.inputs.contains(&inputs) {
        gates::note(&gates::BLAS_SEEN_INPUTS);
        if h.recipes.contains(&recipe) {
            gates::note(&gates::BLAS_SEEN_RECIPE);
        }
    }
}
