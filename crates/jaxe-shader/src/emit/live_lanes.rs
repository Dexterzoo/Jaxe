//! RX 6000 pixel descriptor reads. Based on Triple-J's Sacirema e70ac1a.
//! A table slot copied under exact execution can be stale in a helper's
//! register when AMD reads the first lane back in whole-quad mode.

use super::bitcode::{Attr, Bin, V, pred};
use super::shader::{Shader, view_heap_limit};

#[derive(Clone, Copy)]
struct Source {
    lane: V,
    any: V,
    helper: Option<V>,
}

pub(super) struct LiveLanes {
    pub(super) alpha: bool,
    block: Option<(usize, Source)>,
}

impl LiveLanes {
    pub(super) fn for_pixel(alpha: bool, hash: u64) -> Option<Self> {
        // #450: three loading pipelines have no discard. Use only a ballot
        // of active lanes. Introducing IsHelperLane in that form crashed
        // amdxc64 during pipeline creation in Sacirema's RX 6800 tests.
        let loading = matches!(
            hash,
            0x7b5e_713a_559f_c728 | 0x2cbe_6dcb_808c_eb68 | 0x4674_77a1_9ec4_864e
        );
        (alpha || (loading && super::guard_pixel_lanes())).then_some(Self { alpha, block: None })
    }

    pub(super) fn invalidate(&mut self) {
        self.block = None;
    }
}

impl Shader {
    /// RDNA waves are 32 or 64 lanes. A divergent branch changes the active
    /// mask, and discard can change it even inside the same basic block.
    fn live_source(&mut self, b: usize) -> Source {
        let guard = self.live_lanes.as_ref().unwrap();
        if let Some((block, source)) = guard.block
            && block == b
        {
            return source;
        }
        let t = self.m.bool(true);
        let i32t = self.t.i32;
        let helper = guard
            .alpha
            .then(|| self.op(b, "isHelperLane.i1", Attr::ReadOnly, self.t.i1, 221, &[]));
        let live = helper.map_or(t, |h| self.m.bin(b, Bin::Xor, h, t));
        let four = self.m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let mask = self.op(b, "waveActiveBallot", Attr::NoUnwind, four, 116, &[live]);
        let lo = self.m.extract(b, mask, 0);
        let hi = self.m.extract(b, mask, 1);
        let zero = self.m.i32(0);
        let width = self.m.i32(32);
        let low = self.m.cmp(b, pred::NE, lo, zero);
        let bits = self.m.bin(b, Bin::Or, lo, hi);
        let any = self.m.cmp(b, pred::NE, bits, zero);
        let word = self.m.select(b, low, lo, hi);
        let first = self.op(b, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[word]);
        let base = self.m.select(b, low, zero, width);
        let lane = self.m.bin(b, Bin::Add, base, first);
        // firstbitlow(0) is -1. Never use that as a wave index.
        let lane = self.m.select(b, any, lane, zero);
        let source = Source { lane, any, helper };
        self.live_lanes.as_mut().unwrap().block = Some((b, source));
        source
    }

    pub(super) fn live_heap_index(&mut self, b: usize, index: V, sampler: bool) -> V {
        let source = self.live_source(b);
        // The reserved null view is not a sampler index. Use a valid sampler
        // slot for inactive lanes. Both original heap clamps still apply.
        let fallback = self.m.i32(if sampler { 0 } else { view_heap_limit() });
        let index = if let Some(helper) = source.helper {
            // Keep the input lane-dependent, otherwise the driver can turn
            // this back into a scalar read from a helper's stale register.
            self.m.select(b, helper, fallback, index)
        } else {
            index
        };
        let slot = self.op(
            b,
            "waveReadLaneAt.i32",
            Attr::NoUnwind,
            self.t.i32,
            117,
            &[index, source.lane],
        );
        // The handle is uniform. Masking the broadcast per helper would let
        // a whole-quad scalar read pick the first helper's fallback for live
        // pixels too (#516). Only an empty ballot needs the fallback here.
        self.m.select(b, source.any, slot, fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::Term;

    #[test]
    fn discard_and_divergence_refresh_the_broadcast_source() {
        let mut shader = Shader::new(true);
        shader.live_lanes = LiveLanes::for_pixel(true, 0);
        let b = shader.entry;
        let first = shader.live_source(b);
        assert!(first.helper.is_some());
        assert_eq!(first.lane, shader.live_source(b).lane);
        let dead = first.helper.unwrap();
        shader.op(b, "discard", Attr::NoUnwind, shader.t.void, 82, &[dead]);
        let next = shader.live_source(b);
        assert_ne!(first.lane, next.lane);
        let branch = shader.m.new_block();
        assert_ne!(next.lane, shader.live_source(branch).lane);
    }

    #[test]
    fn entry_killing_every_lane_and_no_discard_both_require_fallback() {
        let mut shader = Shader::new(true);
        let b = shader.entry;
        assert!(!shader.m.usable_discards());
        let yes = shader.m.bool(true);
        let no = shader.m.bool(false);
        shader.op(b, "discard", Attr::NoUnwind, shader.t.void, 82, &[no]);
        assert!(!shader.m.usable_discards());
        let leave = shader.m.new_block();
        let keep = shader.m.new_block();
        let test = shader.op(b, "isHelperLane.i1", Attr::ReadOnly, shader.t.i1, 221, &[]);
        shader.m.terminate(b, Term::CondBr(test, leave, keep));
        shader.op(leave, "discard", Attr::NoUnwind, shader.t.void, 82, &[yes]);
        assert!(shader.m.usable_discards());
        shader.op(b, "discard", Attr::NoUnwind, shader.t.void, 82, &[yes]);
        assert!(!shader.m.usable_discards());
    }
}
