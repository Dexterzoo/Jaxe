//! A static rehydrate is reusable only while its original slab record is live.
//! A destination address alone is not an identity. Inspired by ReVIctory fc748cc.
use super::*;

// Attribute only the first rejected source in each candidate. The original
// aggregate counts candidates, not the number of sources or triangles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SourceMiss {
    Mixed,
    PieceBusy,
    PieceMissing,
    PieceVertex,
    PieceOther,
    PieceUnuploaded,
    PieceWritten,
    PieceRefilled,
    PieceRange,
    Fed,
    Taken,
    Uploaded,
    Readback,
    Owned,
    Unwatched,
    GpuWritten,
    Pending,
}

#[cfg(feature = "bench")]
const REASONS: [&str; SourceMiss::Pending as usize + 1] = [
    "mixed", "piece_busy", "piece_missing", "piece_vertex", "piece_other",
    "piece_unuploaded", "piece_written", "piece_refilled", "piece_range",
    "fed", "taken", "uploaded", "readback", "owned", "unwatched", "gpu_written", "pending",
];
#[cfg(feature = "bench")]
static REJECTED: [AtomicU64; REASONS.len()] = [const { AtomicU64::new(0) }; REASONS.len()];
#[cfg(feature = "bench")]
static REJECTED_AFTER_FIRST: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "bench")]
static PACKED_REJECTED: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "bench")]
static PACKED_CHECKS: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "bench")]
static PACKED_HITS: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "bench")]
pub(super) fn append_profile(counts: &mut String) {
    use std::fmt::Write;
    for (name, value) in REASONS.iter().zip(&REJECTED) {
        let _ = write!(counts, " rt_src_{name}={}", value.load(Ordering::Relaxed));
    }
    let _ = write!(counts, " rt_late_reject={}", REJECTED_AFTER_FIRST.load(Ordering::Relaxed));
    let _ = write!(
        counts,
        " rt_packed_range={} rt_packed_checks={} rt_packed_hits={}",
        PACKED_REJECTED.load(Ordering::Relaxed),
        PACKED_CHECKS.load(Ordering::Relaxed),
        PACKED_HITS.load(Ordering::Relaxed)
    );
}

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    !cfg!(feature = "diagnostics")
        && crate::frame_work::enabled()
        && *ENABLED.get_or_init(|| jaxe_core::config::frame_feature("JAXE_STATIC_BLAS_REUSE"))
}

pub(super) fn epoch() -> Option<u64> {
    if !enabled() {
        return None;
    }
    crate::watch::static_epoch()
}

#[derive(PartialEq, Hash)]
struct Recipe {
    flags: u32,
    triangles: Vec<[u64; 8]>,
    decodes: Vec<(usize, (u64, u64), u32, bool)>,
    positions: Vec<(usize, (u64, u64), u32, u32)>,
    transforms: Vec<(usize, u64, [u32; 12])>,
    // IDs identify either individual static pieces or watched CPU shadows.
    placed: bool,
    // Allocation ID, title address, byte count. No resource ownership.
    sources: Vec<(u64, u64, u64)>,
}

pub(super) struct Built {
    recipe: Recipe,
    since: u64,
    pub(super) submitted: AtomicU64,
}

impl Recipe {
    fn capture(job: &Job, sources: Vec<(u64, u64, u64)>) -> Option<Self> {
        if job.top
            || job.flags & (PERFORM_UPDATE | ALLOW_UPDATE) != 0
            || !(1..=64).contains(&job.count)
            || job.count as usize != job.geometries.len()
            || !job.posts.is_empty()
            || sources.is_empty()
        {
            return None;
        }
        let mut triangles = Vec::with_capacity(job.geometries.len());
        for g in &job.geometries {
            if g.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
                return None;
            }
            // SAFETY: checked the active union variant. The transform matrix is
            // stored separately before place_transforms assigns a transient VA.
            let t = unsafe { g.Anonymous.Triangles };
            if t.Transform3x4 != 0 || t.VertexCount == 0 {
                return None;
            }
            triangles.push([
                g.Flags.0 as u64,
                t.IndexFormat.0 as u64,
                t.VertexFormat.0 as u64,
                t.IndexCount.into(),
                t.VertexCount.into(),
                t.IndexBuffer,
                t.VertexBuffer.StartAddress,
                t.VertexBuffer.StrideInBytes,
            ]);
        }
        Some(Self {
            flags: job.flags,
            triangles,
            sources,
            placed: false,
            decodes: job.decodes.clone(),
            positions: job.positions.clone(),
            transforms: job.transforms.clone(),
        })
    }
}

impl Built {
    fn reusable(
        &self,
        next: &Recipe,
        finished: u64,
        unchanged: impl FnOnce(u64, &[(u64, u64, u64)]) -> bool,
    ) -> bool {
        let submitted = self.submitted.load(Ordering::Acquire);
        let miss = if submitted == 0 || submitted > finished {
            &crate::work::STATIC_INFLIGHT
        } else if self.recipe != *next {
            &crate::work::STATIC_CHANGED
        } else if !next.placed && !unchanged(self.since, &next.sources) {
            &crate::work::STATIC_DIRTY
        } else {
            return true;
        };
        miss.fetch_add(1, Ordering::Relaxed);
        false
    }
}

// geometry() emits the vertex copy first, then an optional index copy.
// Require both the right slot and the decoder's actual GPU address. A vertex
// buffer or raw index stream may alias a perfectly valid packed header.
fn packed_index(job: &Job, slot: usize, gpu: u64) -> bool {
    if job.top || job.decodes.is_empty() || job.geometries.len() > 64 {
        return false;
    }
    let mut next = 0;
    for (i, g) in job.geometries.iter().enumerate() {
        if g.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
            return false;
        }
        // SAFETY: checked the active union variant.
        let t = unsafe { g.Anonymous.Triangles };
        next += usize::from(t.VertexCount != 0);
        if t.IndexFormat != DXGI_FORMAT_UNKNOWN {
            if next == slot {
                return t.IndexFormat == DXGI_FORMAT_R16_UINT && job.decodes.iter().any(
                    |&(geom, (address, bias), _, _)| geom == i && address.checked_add(bias) == Some(gpu),
                );
            }
            next += 1;
        }
    }
    false
}

// Only the pager offers records after removing their names. Rebuilds,
// compactions and replacements must never leave a writable alias.
mod pool;
mod history;

use crate::gpu_cost::gates;
use pool::{Pool, Removed};

static RETIRED: Mutex<Option<Pool<Structure>>> = Mutex::new(None);
// A fast hint for pressure trimming at present. The pool is authoritative.
static PINNED: AtomicU64 = AtomicU64::new(0);
static SAVED: AtomicU64 = AtomicU64::new(0);
static RECOVERED: AtomicU64 = AtomicU64::new(0);

/// Reconcile with the last published DXGI budget even if streaming has
/// stopped. Never query DXGI or release a slab while holding the cache.
pub(crate) fn trim_retired() {
    let count = PINNED.load(Ordering::Relaxed);
    if count == 0 {
        return;
    }
    let limit = pool::budget(crate::cardmem::room().1);
    if count <= limit as u64 {
        return;
    }
    let mut old = Removed::new();
    if let Ok(mut guard) = RETIRED.try_lock()
        && let Some(cache) = guard.as_mut()
    {
        cache.trim(limit, &mut old);
        PINNED.store(cache.slabs() as u64, Ordering::Relaxed);
    }
    if gates::enabled() {
        gates::BLAS_PRESSURE_EVICTED.fetch_add(old.len() as u64, Ordering::Relaxed);
    }
}

fn recover_enabled() -> bool {
    static TRIAL: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::trial(&TRIAL, "JAXE_STATIC_BLAS_RECOVER")
}

pub(super) fn retire(s: Structure) -> Option<Structure> {
    let (Some(built), Some(lease), Some(range)) = (&s.retained, &s.lease, &s.range) else {
        return Some(s);
    };
    let submitted = built.submitted.load(Ordering::Acquire);
    if !recover_enabled()
        || !built.recipe.placed
        || s.top
        || s.compactable
        || s.compacted.is_some()
        || s.updated.is_some()
        || lease.len > SLAB_OWN
        || range.len > 32 << 10
        || submitted == 0
        || submitted > crate::host::finished()
    {
        return Some(s);
    }
    // Admission must not evict a valid slab for a known dead source.
    // The full recovery checks are still required if this snapshot races.
    let limit = pool::budget(crate::cardmem::room().1);
    if limit == 0 {
        gates::note(&gates::BLAS_RETIRE_PRESSURE);
        trim_retired();
        return Some(s);
    }
    match crate::pieces::retained_sources_live(&built.recipe.sources) {
        Some(true) => {}
        other => {
            gates::note(if other.is_none() {
                &gates::BLAS_RETIRE_BUSY
            } else {
                &gates::BLAS_RETIRE_STALE
            });
            return Some(s);
        }
    }
    let Some(&key) = built.recipe.sources.first() else { return Some(s) };
    let slab = lease.slab;
    let positions = pool::Positions { at: range.at, len: range.len };
    let trace = gates::enabled().then(|| history::fingerprints(&built.recipe));
    let mut old = Removed::new();
    let Ok(mut guard) = RETIRED.try_lock() else {
        gates::note(&gates::BLAS_RETIRE_LOCKED);
        return Some(s);
    };
    let cache = guard.get_or_insert_with(Pool::new);
    let evicted = cache.insert(key, slab, positions, s, limit, &mut old);
    PINNED.store(cache.slabs() as u64, Ordering::Relaxed);
    drop(guard);
    if let Some(keys) = trace {
        history::remember(keys, slab, limit, positions);
        if evicted != 0 {
            gates::note(&gates::BLAS_SLAB_SWITCH);
            gates::BLAS_SLAB_EVICTED.fetch_add(evicted as u64, Ordering::Relaxed);
        }
        if old.len() > evicted {
            gates::BLAS_CAPACITY.fetch_add((old.len() - evicted) as u64, Ordering::Relaxed);
        }
    }
    SAVED.fetch_add(1, Ordering::Relaxed);
    old.first
}

fn recover(m: &mut BTreeMap<u64, Structure>, dest: u64, next: &Recipe) -> bool {
    if !next.placed || !recover_enabled() || m.contains_key(&dest) {
        return false;
    }
    let Some(&key) = next.sources.first() else { return false };
    let Ok(mut guard) = RETIRED.try_lock() else {
        gates::note(&gates::BLAS_LOOKUP_LOCKED);
        return false;
    };
    let Some(cache) = guard.as_mut() else { return false };
    let mut matched_sources = false;
    let mut matched_recipe = false;
    let record = cache.take(key, |s| {
        let built = s.retained.as_ref().unwrap();
        if built.recipe != *next {
            if gates::enabled() && built.recipe.sources == next.sources {
                matched_sources = true;
            }
            return false;
        }
        matched_recipe = true;
        let submitted = built.submitted.load(Ordering::Acquire);
        // Keep the completion, position, recording and live TLAS checks.
        // get_mut also rejects a pending weak compaction request.
        submitted != 0
            && submitted <= crate::host::finished()
            && Arc::strong_count(built) == 1
            && Arc::get_mut(s.lease.as_mut().unwrap()).is_some()
            && Arc::strong_count(s.range.as_ref().unwrap()) == 1
    });
    if record.is_some() {
        PINNED.store(cache.slabs() as u64, Ordering::Relaxed);
    }
    drop(guard);
    if gates::enabled() {
        history::lookup(next, record.is_some(), matched_recipe, matched_sources);
    }
    let Some(record) = record else {
        gates::note(if matched_recipe {
            &gates::BLAS_HELD
        } else if matched_sources {
            &gates::BLAS_DIFFERENT_RECIPE
        } else {
            &gates::BLAS_NOT_RETAINED
        });
        return false;
    };
    // put also invalidates the address table built by live().
    put(m, dest, record);
    RECOVERED.fetch_add(1, Ordering::Relaxed);
    true
}

pub(crate) fn recovery_counts() -> (u64, u64) {
    (SAVED.load(Ordering::Relaxed), RECOVERED.load(Ordering::Relaxed))
}

pub(super) fn reuse_or_track(job: &mut Job, first: usize, since: u64) -> bool {
    #[cfg(feature = "bench")]
    let mut proven = false;
    let next = COPIES.with_borrow(|copies| {
        let src = &copies[first..];
        let placed = src.first().is_some_and(|(s, _, _)| s.pieces_buffer());
        static PAIR: OnceLock<bool> = OnceLock::new();
        let pair = if placed && src.len() == 2 && src[1].0.pieces_buffer()
            && crate::perf_flags::trial(&PAIR, "JAXE_STATIC_BLAS_PAIR")
        {
            // Validate both IDs before allocating or acquiring the map lock.
            let proof = crate::pieces::static_pair(
                [(src[0].1, src[0].2), (src[1].1, src[1].2)],
                |slot| !job.decodes.is_empty()
                    && packed_index(job, slot, src[slot].0.gpu(src[slot].1)),
            );
            gates::note(&gates::BLAS_PAIRS);
            gates::note(if matches!(proof, [Ok(_), Ok(_)]) {
                &gates::PAIR_VALID
            } else {
                &gates::PAIR_REJECTED
            });
            Some(proof)
        } else {
            None
        };
        // Most misses here are source rejections. Don't allocate a recipe's
        // source list before the first copy has a usable allocation identity.
        let mut sources = Vec::new();
        for (slot, (s, at, n)) in src.iter().enumerate() {
            let id = if placed != s.pieces_buffer() {
                Err(SourceMiss::Mixed)
            } else if let Some(proof) = &pair {
                proof[slot]
            } else if placed {
                crate::pieces::static_input(*at, *n, || packed_index(job, slot, s.gpu(*at)))
            } else {
                s.static_rt_source().map(|id| (id, false))
            };
            let id = match id {
                Ok((id, _exact)) => {
                    #[cfg(feature = "bench")]
                    {
                        proven |= _exact;
                    }
                    id
                }
                Err(_reason) => {
                    #[cfg(feature = "bench")]
                    {
                        REJECTED[_reason as usize].fetch_add(1, Ordering::Relaxed);
                        if _reason == SourceMiss::PieceRange && packed_index(job, slot, s.gpu(*at)) {
                            PACKED_REJECTED.fetch_add(1, Ordering::Relaxed);
                        }
                        if !sources.is_empty() {
                            REJECTED_AFTER_FIRST.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    crate::work::STATIC_SOURCE.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
            };
            if sources.is_empty() {
                sources.reserve_exact(src.len());
            }
            sources.push((id, *at, *n));
        }
        let mut next = Recipe::capture(job, sources);
        if let Some(r) = &mut next {
            r.placed = placed;
        }
        if next.is_none() {
            crate::work::STATIC_INELIGIBLE.fetch_add(1, Ordering::Relaxed);
        }
        next
    });
    let Some(next) = next else { return false };
    crate::work::STATIC_CHECKS.fetch_add(1, Ordering::Relaxed);
    #[cfg(feature = "bench")]
    if proven {
        PACKED_CHECKS.fetch_add(1, Ordering::Relaxed);
    }
    // Check under the destination map lock. Guard and journal contention fail
    // closed. Only streaming release can offer a record for later recovery.
    let hit = {
        let mut guard = map();
        let retained = guard.as_ref()
            .and_then(|m| m.get(&job.dest))
            .filter(|s| !s.top && s.lease.is_some() && s.range.is_some())
            .and_then(|s| s.retained.as_ref());
        if let Some(s) = retained {
            s.reusable(&next, crate::host::finished(), crate::watch::static_unchanged)
        } else if guard.as_mut().is_some_and(|m| recover(m, job.dest, &next)) {
            true
        } else {
            use crate::gpu_cost::gates;
            if gates::enabled() {
                gates::note(if guard.as_ref().is_some_and(|m| m.contains_key(&job.dest)) {
                    &gates::BLAS_NO_RECIPE
                } else {
                    &gates::BLAS_NO_DEST
                });
            }
            crate::work::STATIC_COLD.fetch_add(1, Ordering::Relaxed);
            false
        }
    };
    if hit {
        COPIES.with_borrow_mut(|copies| copies.truncate(first));
        crate::work::STATIC_HITS.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "bench")]
        if proven {
            PACKED_HITS.fetch_add(1, Ordering::Relaxed);
        }
    } else {
        job.retained = Some(Arc::new(Built {
            recipe: next,
            since,
            submitted: AtomicU64::new(0),
        }));
    }
    hit
}

#[test]
fn normal_build_uses_the_default_unless_frame_work_or_reuse_is_disabled() {
    let expected = !cfg!(feature = "diagnostics")
        && crate::frame_work::enabled()
        && jaxe_core::config::frame_feature("JAXE_STATIC_BLAS_REUSE");
    assert_eq!(enabled(), expected);
    if !expected {
        assert!(epoch().is_none());
    }
}

#[test]
fn retained_recipe_needs_completion_and_unchanged_inputs() {
    let make = || Recipe {
        flags: 4,
        triangles: vec![[1; 8]],
        decodes: vec![],
        positions: vec![],
        transforms: vec![(0, 100, [0; 12])],
        sources: vec![(1, 200, 4096)],
        placed: false,
    };
    let built = Built {
        recipe: make(),
        since: 20,
        submitted: AtomicU64::new(0),
    };
    assert!(!built.reusable(&make(), 40, |_, _| true));
    built.submitted.store(42, Ordering::Release);
    assert!(!built.reusable(&make(), 41, |_, _| true));
    assert!(built.reusable(&make(), 42, |epoch, ranges| epoch == 20
        && ranges[0].2 == 4096));
    assert!(!built.reusable(&make(), 43, |_, _| false));
    let mut next = make();
    next.transforms[0].2[5] = 1;
    assert!(!built.reusable(&next, 43, |_, _| true));
    next = make();
    next.sources[0].0 += 1;
    assert!(!built.reusable(&next, 43, |_, _| true));
    built.submitted.store(44, Ordering::Release);
    assert!(!built.reusable(&make(), 43, |_, _| true));
}

#[test]
fn retained_recipe_excludes_updates_posts_and_incomplete_inputs() {
    let mut job = static_job();
    let capture = |j: &Job| Recipe::capture(j, vec![(3, 10, 128)]);
    assert!(capture(&job).is_none());
    job.geometries[0].Anonymous.Triangles.VertexCount = 3;
    assert!(Recipe::capture(&job, vec![]).is_none());
    let before = capture(&job).unwrap();
    job.geometries[0].Anonymous.Triangles.IndexBuffer = 123;
    assert!(before != capture(&job).unwrap());
    for flags in [PERFORM_UPDATE, ALLOW_UPDATE] {
        job.flags = flags;
        assert!(capture(&job).is_none());
    }
    job.flags = 0;
    job.top = true;
    assert!(capture(&job).is_none());
    job.top = false;
    job.posts.push(2);
    assert!(capture(&job).is_none());
}

#[test]
#[ignore = "isolated D3D12 ray tracing device with default frame settings"]
fn packed_blas_needs_a_proven_index_slot_and_completed_build() {
    let host = host().unwrap();
    let ready = make_ready().unwrap();
    let (buffer, data) = host
        .upload_buffer(crate::hostmem::Pool::RayTracing, 1024)
        .unwrap();
    let triangle = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.];
    let indices: Vec<_> = [1u32, 1, 0, 0, 0, 0, 0, 1 << 7 | 2 << 14, 1 << 16, 2]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    // SAFETY: disjoint ranges in the fresh 1024-byte upload.
    let va = unsafe {
        std::ptr::copy_nonoverlapping(triangle.as_ptr(), data.cast(), triangle.len());
        std::ptr::copy_nonoverlapping(indices.as_ptr(), data.add(256), indices.len());
        buffer.GetGPUVirtualAddress()
    };
    let vb = 0x20000;
    let ib = vb + 256;
    let source = Arc::new(crate::shadow::Shadow::pieces(buffer, vb, 1024));
    crate::pieces::test_static_piece(vb, 1, None);
    crate::pieces::test_static_piece(ib, 2, Some(&indices));
    let len = crate::bvh::packed_indices(indices.as_ptr() as u64);
    assert_eq!(len, 292);
    assert_eq!(crate::pieces::static_input(ib, len, || false), Err(SourceMiss::PieceRange));
    assert_eq!(crate::pieces::static_input(ib + 4, len, || true), Err(SourceMiss::PieceRange));
    let attempt = |swap| {
        let mut job = static_job();
        let t = unsafe { &mut job.geometries[0].Anonymous.Triangles };
        t.VertexCount = 3;
        t.VertexFormat = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT;
        t.VertexBuffer.StartAddress = va;
        t.VertexBuffer.StrideInBytes = 12;
        t.IndexCount = 3;
        t.IndexFormat = DXGI_FORMAT_R16_UINT;
        job.decodes.push((0, (va + 256, 0), 1, swap));
        assert!(!packed_index(&job, 0, va + 256));
        assert!(!packed_index(&job, 1, va));
        COPIES.with_borrow_mut(|copies| {
            copies.push((source.clone(), vb, 36));
            copies.push((source.clone(), ib, len));
        });
        let hit = reuse_or_track(&mut job, 0, epoch().unwrap());
        COPIES.with_borrow_mut(|copies| {
            assert_eq!(copies.len(), if hit { 0 } else { 2 });
            copies.clear();
        });
        (hit, job)
    };
    let (hit, mut first) = attempt(false);
    assert!(!hit && first.retained.is_some());
    if crate::gpu_cost::gates::enabled() {
        let paired = std::env::var("JAXE_STATIC_BLAS_PAIR").is_ok_and(|v| v.trim() == "1");
        assert_eq!(crate::gpu_cost::gates::BLAS_PAIRS.load(Ordering::Relaxed), u64::from(paired));
    }
    let dest = first.dest;
    size_job(&ready, &mut first);
    let list = host.new_list().unwrap();
    list.note_gpu_work();
    record_jobs(&ready, &list, vec![first], true);
    // This batch has one packed decode. Its post-decode UAV barrier
    // already covers the build unless a device or debug guard intervenes.
    let narrow = crate::gpu_cost::barriers() && !cfg!(feature = "diagnostics")
        && !RDNA2_GUARD.load(Ordering::Relaxed) && !build_barriers();
    assert_eq!(crate::gpu_cost::RT_WAITS.load(Ordering::Relaxed), u64::from(narrow));
    assert!(!attempt(false).0);
    list.close();
    host.execute(&[&list]);
    unsafe { ready.device.GetDeviceRemovedReason() }.unwrap();
    assert!(attempt(false).0);
    assert!(!attempt(true).0);
    crate::pieces::test_static_piece(ib, 3, Some(&indices));
    assert!(!attempt(false).0);
    crate::pieces::gpu_written(ib, 4);
    assert!(attempt(false).1.retained.is_none());
    #[cfg(feature = "bench")]
    {
        assert_eq!(PACKED_CHECKS.load(Ordering::Relaxed), 5);
        assert_eq!(PACKED_HITS.load(Ordering::Relaxed), 1);
    }
    gone(map().as_mut().unwrap(), dest);
}

#[test]
#[ignore = "isolated D3D12 ray tracing device with default frame settings"]
fn completed_blas_is_reused_until_a_piece_is_replaced_or_written() {
    check_completed_blas(ReleaseCase::Ordinary);
}

#[test]
#[ignore = "isolated D3D12 ray tracing device with default frame settings"]
fn pager_release_skips_blas_whose_source_was_freed_first() {
    check_completed_blas(ReleaseCase::FreeInput);
}

#[test]
#[ignore = "isolated D3D12 ray tracing device with default frame settings"]
fn interleaved_slabs_recover_only_the_matching_geometry() {
    check_completed_blas(ReleaseCase::Interleave);
}

#[test]
#[ignore = "isolated D3D12 ray tracing device with default frame settings"]
fn small_position_ranges_survive_a_burst_of_other_builds() {
    check_completed_blas(ReleaseCase::Burst);
}

#[cfg(test)]
enum ReleaseCase {
    Ordinary,
    FreeInput,
    Interleave,
    Burst,
}

#[cfg(test)]
fn check_completed_blas(case: ReleaseCase) {
    let release_input = matches!(case, ReleaseCase::FreeInput);
    let interleave = matches!(case, ReleaseCase::Interleave);
    let burst = matches!(case, ReleaseCase::Burst);
    let host = host().unwrap();
    let ready = READY.get_or_init(make_ready).as_ref().unwrap();
    let (vertices, data) = host
        .upload_buffer(crate::hostmem::Pool::RayTracing, 256)
        .unwrap();
    let triangle = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.];
    let va = unsafe {
        std::ptr::copy_nonoverlapping(triangle.as_ptr(), data.cast(), triangle.len());
        vertices.GetGPUVirtualAddress()
    };
    let address = 0x10000;
    let source = Arc::new(crate::shadow::Shadow::pieces(vertices, address, 256));
    crate::pieces::test_static_piece(address, 7, None);
    assert_eq!(crate::pieces::static_input(address, 37, || false), Err(SourceMiss::PieceRange));
    let make = |opaque: bool| {
        let mut job = static_job();
        if opaque {
            job.geometries[0].Flags = D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE;
        }
        let t = unsafe { &mut job.geometries[0].Anonymous.Triangles };
        t.VertexCount = 3;
        t.VertexFormat = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT;
        t.VertexBuffer.StartAddress = va;
        t.VertexBuffer.StrideInBytes = 12;
        COPIES.with_borrow_mut(|copies| copies.push((source.clone(), address, 36)));
        let hit = reuse_or_track(&mut job, 0, epoch().unwrap());
        COPIES.with_borrow_mut(|copies| {
            assert_eq!(copies.len(), usize::from(!hit));
            copies.clear();
        });
        (hit, job)
    };
    let attempt = || make(false);
    let (hit, mut first) = attempt();
    assert!(!hit && first.retained.is_some());
    let dest = first.dest;
    size_job(&ready, &mut first);
    let list = host.new_list().unwrap();
    list.note_gpu_work();
    record_jobs(&ready, &list, vec![first], true);
    assert!(!attempt().0);
    list.close();
    host.execute(&[&list]);
    unsafe { ready.device.GetDeviceRemovedReason() }.unwrap();
    assert!(attempt().0);
    drop(list);
    let (gpu, held) = {
        let m = map();
        let live = &m.as_ref().unwrap()[&dest];
        (live.gpu, live.lease.clone().unwrap())
    };
    crate::cardmem::set_room(Some(2 << 30));
    released(dest as usize, 1);
    assert!(!map().as_ref().unwrap().contains_key(&dest));
    if interleave {
        // Fill the rest of the first real slab. Build a different recipe
        // using exactly the same input IDs and address in a second slab.
        let a = Lease::take(SLAB_OWN).unwrap();
        let b = Lease::take(SLAB_OWN - held.len).unwrap();
        assert_eq!((a.slab, b.slab), (held.slab, held.slab));
        let (hit, mut other) = make(true);
        assert!(!hit && other.retained.is_some());
        size_job(&ready, &mut other);
        let list = host.new_list().unwrap();
        list.note_gpu_work();
        record_jobs(&ready, &list, vec![other], true);
        list.close();
        host.execute(&[&list]);
        drop(list);
        unsafe { ready.device.GetDeviceRemovedReason() }.unwrap();
        assert_ne!(map().as_ref().unwrap()[&dest].lease.as_ref().unwrap().slab, held.slab);
        crate::cardmem::set_room(Some(2 << 30));
        released(dest as usize, 1);
    }
    if burst {
        // Same immutable input, different flags. All jobs are prepared before
        // execution, so each has a distinct lease and position range.
        let jobs = (1..=80).map(|i| {
            let (hit, mut other) = make(true);
            assert!(!hit && other.retained.is_some());
            other.dest = dest + i * 256;
            size_job(&ready, &mut other);
            other
        }).collect();
        let list = host.new_list().unwrap();
        list.note_gpu_work();
        record_jobs(&ready, &list, jobs, true);
        list.close();
        host.execute(&[&list]);
        drop(list);
        unsafe { ready.device.GetDeviceRemovedReason() }.unwrap();
        crate::cardmem::set_room(Some(2 << 30));
        released(dest as usize + 1, 80 * 256);
        if recover_enabled() {
            assert_eq!(recovery_counts(), (81, 0));
        }
    }
    // A reference from an earlier top-level structure blocks recovery.
    assert!(!attempt().0);
    // The compaction worker can still upgrade its weak source lease.
    let pending = Arc::downgrade(&held);
    drop(held);
    assert!(!attempt().0, "pending compaction still names this allocation");
    drop(pending);
    let restore = std::env::var("JAXE_STATIC_BLAS_RECOVER").is_ok_and(|v| v.trim() == "1");
    assert_eq!(attempt().0, restore);
    if restore {
        assert_eq!(map().as_ref().unwrap()[&dest].gpu, gpu);
        // Both pager paths retire the pieces before the structures in a block.
        let saved = recovery_counts().0;
        if release_input {
            crate::pieces::release_test_source(address, dest as usize);
            assert_eq!(crate::pieces::static_input(address, 36, || false), Err(SourceMiss::PieceMissing));
        }
        released(dest as usize, 1);
        if release_input {
            assert_eq!(recovery_counts().0, saved, "retained a BLAS whose source was freed");
        } else {
            assert_eq!(recovery_counts().0, saved + 1);
        }
        if interleave {
            assert_eq!(PINNED.load(Ordering::Relaxed), 2);
            crate::cardmem::set_room(Some(0));
            trim_retired();
            assert_eq!(PINNED.load(Ordering::Relaxed), 0);
            assert!(!attempt().0);
            if gates::enabled() {
                assert_eq!(gates::BLAS_PRESSURE_EVICTED.load(Ordering::Relaxed), 2);
                assert!(gates::BLAS_HELD.load(Ordering::Relaxed) >= 2);
                assert!(gates::BLAS_SEEN_RECIPE.load(Ordering::Relaxed) >= 1);
            }
        }
        // A new allocation at exactly the old address must force a build.
    }
    crate::pieces::test_static_piece(address, 8, None);
    assert!(!attempt().0);
    crate::pieces::gpu_written(address, 36);
    let (hit, next) = attempt();
    assert!(!hit && next.retained.is_none());
    #[cfg(feature = "bench")]
    {
        let mut line = String::new();
        super::append_build_profile(&mut line);
        assert!(line.contains(" rt_src_piece_written=1 "), "{line}");
        assert!(line.contains(" rt_late_reject=0 "), "{line}");
        let builds = if burst { 81 } else if interleave { 2 } else { 1 };
        assert!(line.contains(&format!(" rt_blas_rehydrate={builds} ")), "{line}");
        assert!(line.contains(" rt_blas_refit=0 "), "{line}");
        assert_eq!(REJECTED.iter().map(|n| n.load(Ordering::Relaxed)).sum::<u64>(), 1);
    }
    gone(map().as_mut().unwrap(), dest);
}
