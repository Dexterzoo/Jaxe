//! Only the pairing vtables reach this recorder. A candidate is a complete
//! call even if the stream ends right here. The next matching call can
//! extend it only while both are still owned by the recording thread.
use super::*;
use pairs::Result as Outcome;

fn single_mesh(layout: Option<(u32, &[[u32; 4]])>, max: u32, counted: bool) -> bool {
    max == 1 && !counted && matches!(layout, Some((12, [[crate::indirect::MESH, ..]])))
}

pub(super) extern "system" fn indirect(
    this: This,
    signature: This,
    max: u32,
    arguments: This,
    at: u64,
    count: This,
    count_at: u64,
) {
    if this.is_null()
        || arguments.is_null()
        || !single_mesh(crate::signature::layout(signature), max, !count.is_null())
    {
        return super::indirect(this, signature, max, arguments, at, count, count_at);
    }
    record(this, signature, arguments, at);
}

const MAX_EDITS: usize = 8;

pub(super) fn batching() -> bool {
    static BATCH: OnceLock<bool> = OnceLock::new();
    !cfg!(feature = "diagnostics")
        && jaxe_shader::emit::rdna1()
        && !crate::barriers::legacy::enabled()
        && pairs::mode() == pairs::Mode::Execute
        && *BATCH.get_or_init(|| std::env::var("JAXE_RDNA1_BATCH").as_deref() == Ok("1"))
}

// A candidate always remains a complete, replayable stream entry. Its
// method changes only while the original recorder owns the open chunk.
// No lookahead past another command or a handover is permitted.
pub(super) fn edit(this: This, edit: pairs::Edit, original: usize) -> bool {
    if this.is_null() || cfg!(feature = "diagnostics") { return false; }
    let s = stream(this);
    let end = s.candidate_end.get();
    if end == 0 { return false; }
    let count = s.candidate_edits.get();
    // SAFETY: this is the only recording thread. The candidate end is the
    // exclusive end of the original five words, before the count and edits.
    let words = unsafe { &mut *s.open.get() };
    if count >= MAX_EDITS || words.len() != edit_end(end, count) {
        return false;
    }
    if count == 0 {
        words[end - 5] = with_edits::<false> as Run as usize as u64;
        words.push(0);
    }
    words[end] = (count + 1) as u64;
    words.extend(edit.words());
    words[end - 4] = words.len() as u64;
    s.candidate_edits.set(count + 1);
    s.saved_words.set(s.saved_words.get() + original - 3 - usize::from(count == 0));
    if full(s, words.len()) { hand_over(this, s); }
    true
}

fn edit_end(end: usize, n: usize) -> usize {
    if n == 0 { end } else { end + 1 + 3 * n }
}

pub(super) fn record(this: This, signature: This, arguments: This, at: u64) {
    let s = stream(this);
    // SAFETY: only the recording thread touches the open chunk.
    let joined = unsafe {
        let words = &mut *s.open.get();
        let end = s.candidate_end.replace(0);
        let count = s.candidate_edits.replace(0);
        // Keep the existing adjacency statistics about the original calls.
        pairs::single(words, end, count);
        if count == 0 {
            extend(words, end, jaxe_shader::emit::rdna1(), signature.word(), arguments.word(), at)
        } else if end >= 5 && words.len() == edit_end(end, count) {
            words[end - 5] = with_edits::<true> as Run as usize as u64;
            words.extend([signature.word(), arguments.word(), at]);
            words[end - 4] = words.len() as u64;
            s.saved_words.set(s.saved_words.get() + 2);
            true
        } else {
            false
        }
    };
    if joined {
        // The extra call is not a separate stream entry.
        COUNTS[0].fetch_add(1, Relaxed);
        // SAFETY: still on the recording thread.
        if full(s, unsafe { (*s.open.get()).len() }) {
            hand_over(this, s);
        }
    } else {
        note(this, single, |w| {
            w.extend([signature.word(), arguments.word(), at]);
            s.candidate_end.set(w.len());
        });
    }
}

// Header, signature, arguments and offset. A different intervening call
// necessarily adds a header and invalidates the remembered end.
fn extend(words: &mut Vec<u64>, end: usize, rdna1: bool, signature: u64, arguments: u64, at: u64) -> bool {
    // Both calls already passed single_mesh. RDNA1 can bind separate
    // argument views. Preserve both originals in case replay declines.
    if end < 5 || end != words.len()
        || (!rdna1 && words[end - 3..end - 1] != [signature, arguments])
    {
        return false;
    }
    words[end - 5] = pair as Run as usize as u64;
    words[end - 4] = (end + 3) as u64;
    words.extend([signature, arguments, at]);
    true
}

pub(super) unsafe fn single(this: This, w: *mut u64) {
    // SAFETY: indirect wrote exactly these three words.
    let [sig, args, at] = unsafe { w.cast::<[u64; 3]>().read() };
    execute_indirect(
        this,
        This::unword(sig),
        1,
        This::unword(args),
        at,
        std::ptr::null_mut(),
        0,
    );
}

unsafe fn pair(this: This, w: *mut u64) {
    // SAFETY: extend wrote two complete single-call payloads.
    let calls = unsafe { w.cast::<[[u64; 3]; 2]>().read() };
    replay(this, calls, pairs::Edits::default());
}

unsafe fn with_edits<const PAIRED: bool>(this: This, w: *mut u64) {
    // SAFETY: edit writes three first-call words, a count and that many
    // triples. Only record installs the paired variant, after appending the
    // second triple in the same chunk.
    let (a, edits) = unsafe {
        let n = *w.add(3) as usize;
        assert!((1..=MAX_EDITS).contains(&n));
        (w.cast::<[u64; 3]>().read(), std::slice::from_raw_parts(w.add(4).cast::<[u64; 3]>(), n))
    };
    COUNTS[0].fetch_add(edits.len() as u64, Relaxed);
    if PAIRED {
        // SAFETY: second call follows the complete edit slice.
        let b = unsafe { w.add(4 + edits.len() * 3).cast::<[u64; 3]>().read() };
        replay(this, [a, b], pairs::Edits(edits));
    } else {
        // SAFETY: first three words retain the original call.
        unsafe { single(this, w) };
        with_state(this, |_, state| pairs::Edits(edits).apply(state));
    }
}

fn replay(this: This, calls: [[u64; 3]; 2], mut edits: pairs::Edits<'_>) {
    let changed = !edits.0.is_empty();
    let mut result = Outcome::Arguments;
    let inputs = calls.map(|[_, args, at]| {
        crate::resource::buffer_bytes(This::unword(args)).map(|(base, size)| (base as u64, size, at))
    });
    if let [Some(a), Some(b)] = inputs
        && let Some(addresses) = pairs::records([a, b])
    {
        with_state(this, |list, state| {
            result = state.mesh_pair(list, addresses, pairs::mode(), &mut edits);
        });
    }
    if changed {
        pairs::WITH_EDITS.fetch_add(1, Relaxed);
        if result == Outcome::Paired {
            pairs::BATCHED.fetch_add(1, Relaxed);
        }
    }
    pairs::count(result);
    let consumed = result.consumed();
    for _ in 0..consumed {
        crate::frame_lab::note(crate::frame_lab::Op::Indirect);
        count_draw();
    }
    for (i, [sig, args, at]) in calls.into_iter().enumerate().skip(consumed) {
        // A refusal before draw two leaves the updates pending. If binding
        // draw two failed, its updates have already been consumed.
        if i == 1 && !edits.0.is_empty() {
            with_state(this, |_, state| edits.apply(state));
        }
        execute_indirect(this, This::unword(sig), 1, This::unword(args), at, std::ptr::null_mut(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "isolated device with recorded lists and JAXE_RDNA1_BATCH=1"]
    fn rdna1_root_edits_batch_only_within_one_recording_chunk() {
        use std::ptr::null;
        let _h = crate::host::host().unwrap();
        jaxe_shader::emit::set_rdna1(false, true, true, false);
        crate::mesh_emu::set_rdna1(8192, true);
        assert!(on());
        let mut allocator = null();
        let mut list = null();
        assert_eq!(create_allocator(null(), 0, &ALLOCATOR_IIDS[0], &mut allocator), S_OK);
        assert_eq!(create_list(null(), 0, 0, allocator, null(), &LIST_IIDS[0], &mut list), S_OK);
        let s = stream(list);
        // Missing handles deliberately force replay through the original calls.
        let first = || record(list, null(), null(), 16);
        let second = || record(list, null(), null(), 48);
        first();
        assert!(batching());
        let newer = crate::device::newer();
        let slot = |i| if newer { newer_slot(i) } else { i };
        type Constant = extern "system" fn(This, u32, u32, u32);
        type View = extern "system" fn(This, u32, u64);
        // SAFETY: exercise the exact graphics constant and CBV slots on a live list.
        let (constant, view) = unsafe {
            let table = (*list).table();
            (std::mem::transmute::<*const (), Constant>(*table.add(slot(38))),
             std::mem::transmute::<*const (), View>(*table.add(slot(42))))
        };
        constant(list, 0, 42, 0);
        view(list, 1, 1234);
        second();
        // SAFETY: sole recorder, the chunk has not been handed over.
        let words = unsafe { &*s.open.get() };
        assert_eq!(words[1] as usize, words.len());
        assert_eq!(s.candidate_end.get(), 0);
        submitted(&[list]);
        let mut checked = false;
        with_state(list, |_, state| {
            state.assert_mesh_edits();
            checked = true;
        });
        assert!(checked);
        assert!(with_recording(list, |_, _| true).is_some());
        first();
        for n in 0..=MAX_EDITS { constant(list, 0, n as u32, 0); }
        second();
        assert_ne!(s.candidate_end.get(), 0);
        submitted(&[list]);
        first();
        view(list, 2, 5678);
        topology(list, 4);
        second();
        assert_ne!(s.candidate_end.get(), 0);
        submitted(&[list]);
        assert_eq!(s.candidate_end.get(), 0);
        second();
        assert_ne!(s.candidate_end.get(), 0);
        submitted(&[list]);
        assert_eq!(released(list), 0);
        assert_eq!(allocator_release(allocator), 0);
    }

    #[test]
    fn only_a_single_uncounted_twelve_byte_mesh_command_can_pair() {
        let mesh = [crate::indirect::MESH, 0, 0, 0];
        let layout = Some((12, std::slice::from_ref(&mesh)));
        assert!(single_mesh(layout, 1, false));
        assert!(!single_mesh(layout, 1, true));
        assert!(!single_mesh(layout, 2, false));
        assert!(!single_mesh(Some((16, &[mesh])), 1, false));
        assert!(!single_mesh(Some((12, &[mesh, mesh])), 1, false));
        assert!(!single_mesh(Some((12, &[[2, 0, 0, 0]])), 1, false));
    }

    #[test]
    fn intervening_calls_and_stream_boundaries_prevent_pairing() {
        let mut words = vec![1, 5, 2, 3, 64];
        let original = words.clone();
        assert!(!extend(&mut words, 0, true, 2, 3, 80));
        assert!(!extend(&mut words, 5, false, 1, 3, 80));
        assert!(!extend(&mut words, 5, false, 2, 4, 80));
        assert_eq!(words, original);
        words.extend([42, 7]);
        assert!(!extend(&mut words, 5, false, 2, 3, 80));
        words.truncate(5);
        assert!(extend(&mut words, 5, false, 2, 3, 80));
        assert_eq!(words[1..], [8, 2, 3, 64, 2, 3, 80]);
        assert!(!extend(&mut words, 5, false, 2, 3, 96));
    }

    #[test]
    fn rdna1_equivalent_calls_keep_both_original_resources_and_offsets() {
        let mut words = vec![1, 5, 2, 3, 64];
        assert!(extend(&mut words, 5, true, 7, 9, 0));
        assert_eq!(words[1..], [8, 2, 3, 64, 7, 9, 0]);
        let mut separated = vec![1, 5, 2, 3, 64, 42, 7];
        assert!(!extend(&mut separated, 5, true, 7, 9, 0));
    }

    #[test]
    fn only_the_opt_in_indirect_method_changes() {
        for newer in [false, true] {
            let normal = table(newer);
            let experiment = pair_table(newer);
            let slot = if newer { newer_slot(59) } else { 59 };
            for i in 0..normal.len() {
                assert_eq!(experiment.0[i] != normal[i], i == slot);
            }
        }
    }
}
