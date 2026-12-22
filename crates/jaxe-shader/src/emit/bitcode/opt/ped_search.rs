//! Adapted from skuza-oss/vodka v0.9.0, amd_branches.rs (GPL-3.0-or-later).
//! LeagueRaINi, VGLALALA and hodenbaer, #1162 and #1489.

use super::{Module, Op, Term, V, pred};

impl Module {
    /// RDNA 3 can take the wrong side of a repeated count test after a
    /// record search (LeagueRaINi, larp-amd#1026, VGLALALA, vodka#1162).
    /// A record other than -1 proves the first search ran. Fold only the
    /// repeated branch. Keeping the skip edge into the join is important:
    /// otherwise REUSE can share a handle from inside the divergent search
    /// loop with code after it, losing lanes on some compilers.
    pub(super) fn fold_ped_search(&mut self) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        let compare = |test: V, k: u32| {
            let V::Inst(i) = test else { return None };
            let Op::Cmp(op, a, b) = self.insts[i as usize].op else {
                return None;
            };
            if !matches!(op, pred::EQ | pred::NE) {
                return None;
            }
            let constant = Some((32, u64::from(k)));
            if self.int_k(a) == constant {
                Some((b, op == pred::EQ))
            } else if self.int_k(b) == constant {
                Some((a, op == pred::EQ))
            } else {
                None
            }
        };
        for &join in &tree.order {
            let Some(Term::CondBr(test, yes, no)) = self.blocks[join].term else {
                continue;
            };
            let Some((V::Inst(phi), equal)) = compare(test, u32::MAX) else {
                continue;
            };
            let found = if equal { no } else { yes };
            if yes == no
                || found == 0
                || tree.preds[found][..] != [join]
                || !self.blocks[join].phis.contains(&phi)
            {
                continue;
            }
            let Op::Phi(incoming) = &self.insts[phi as usize].op else {
                continue;
            };
            let missing = |v| self.int_k(v) == Some((32, u64::from(u32::MAX)));
            if !incoming.iter().any(|&(v, _)| missing(v))
                || incoming.len() != tree.preds[join].len()
                || incoming
                    .iter()
                    .any(|&(_, from)| !tree.preds[join].contains(&from))
                || tree.preds[join]
                    .iter()
                    .any(|p| !incoming.iter().any(|(_, from)| from == p))
            {
                continue;
            }
            // Every incoming edge that could give a record must be on the
            // non-empty side of the same count test. Search its dominators.
            let Some(mut arm) = incoming
                .iter()
                .filter_map(|&(v, from)| (!missing(v)).then_some(from))
                .reduce(|a, b| tree.common(a, b))
            else {
                continue;
            };
            while arm != 0 {
                if let [first] = tree.preds[arm][..]
                    && Self::dominates(&tree.idom, first, join)
                    && !Self::dominates(&tree.idom, arm, join)
                    && let Some(Term::CondBr(c, t, f)) = self.blocks[first].term
                    && t != f
                    && let Some((V::Inst(_), empty)) = compare(c, 0)
                    && arm == (if empty { f } else { t })
                    && let Some((again, t, f)) =
                        tree.order.iter().find_map(|&b| match self.blocks[b].term {
                            Some(Term::CondBr(test, t, f))
                                if test == c && t != f && Self::dominates(&tree.idom, found, b) =>
                            {
                                Some((b, t, f))
                            }
                            _ => None,
                        })
                {
                    let known = self.bool(!empty);
                    self.blocks[again].term = Some(Term::CondBr(known, t, f));
                    return true;
                }
                arm = tree.idom[arm];
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FACTS, FOLD, NEW};
    use super::*;
    use crate::emit::bitcode::{Attr, Bin};

    /// The shape of dd24ff46af3ae6ee's two record searches, cut down: `count == 0` skips
    /// the first search with "not found" (-1), the join of that with what it found is asked
    /// whether it is -1, and the "found" side tests `count == 0` again (or, without
    /// `second_on_same_test`, another value). Returns the module and the blocks (skip, body,
    /// work, exit).
    fn searches(second_on_same_test: bool) -> (Module, [usize; 4]) {
        let mut m = Module::default();
        let i32t = m.int(32);
        let tid_ty = m.func_ty(i32t, vec![i32t, i32t]);
        let tid_fn = m.function("dx.op.threadId.i32", tid_ty, Some(Attr::ReadNone), false);
        let void_ty = m.void();
        let barrier_ty = m.func_ty(void_ty, vec![i32t, i32t]);
        let barrier_fn = m.function("dx.op.barrier", barrier_ty, Some(Attr::NoUnwind), false);
        let [entry, skip, search, join, body, skip2, work, exit] = [(); 8].map(|_| m.new_block());
        let (op_tid, op_bar, zero, one, seven, none) = (
            m.i32(93),
            m.i32(80),
            m.i32(0),
            m.i32(1),
            m.i32(7),
            m.i32(u32::MAX),
        );
        let count = m.call(entry, tid_fn, vec![op_tid, zero]);
        let empty = m.cmp(entry, pred::EQ, count, zero);
        m.terminate(entry, Term::CondBr(empty, skip, search));
        m.terminate(skip, Term::Br(join));
        let found = m.bin(search, Bin::Add, count, one);
        m.terminate(search, Term::Br(join));
        let record = m.phi(join, i32t);
        m.set_phi(record, vec![(none, skip), (found, search)]);
        let some = m.cmp(join, pred::NE, none, record);
        m.terminate(join, Term::CondBr(some, body, exit));
        let again = if second_on_same_test {
            empty
        } else {
            m.cmp(body, pred::EQ, count, seven)
        };
        m.bin(body, Bin::Add, record, one);
        m.terminate(body, Term::CondBr(again, skip2, work));
        m.terminate(skip2, Term::Br(exit));
        m.call(work, barrier_fn, vec![op_bar, one]);
        m.terminate(work, Term::Br(exit));
        m.terminate(exit, Term::Ret);
        (m, [skip, body, work, exit])
    }

    #[test]
    fn only_a_proven_repeat_folds_and_the_skip_still_joins_the_search() {
        for same in [false, true] {
            let (mut m, [skip, body, _, exit]) = searches(same);
            let Some(Term::Br(join)) = m.blocks[skip].term else {
                unreachable!()
            };
            assert_eq!(m.fold_ped_search(), same);
            m.optimise(NEW | FOLD | FACTS);
            assert!(matches!(m.blocks[skip].term, Some(Term::Br(to)) if to == join));
            if same {
                assert!(matches!(m.blocks[body].term, Some(Term::Br(to)) if to == exit));
                assert!(
                    m.blocks[body]
                        .body
                        .iter()
                        .any(|&id| { matches!(m.insts[id as usize].op, Op::Call(..)) })
                );
            } else {
                assert!(matches!(m.blocks[body].term, Some(Term::CondBr(..))));
            }
        }
    }

    #[test]
    fn an_empty_search_that_can_still_supply_a_record_keeps_the_count_test() {
        let (mut m, [skip, body, ..]) = searches(true);
        let Some(Term::Br(join)) = m.blocks[skip].term else {
            unreachable!()
        };
        let extra = m.new_block();
        let zero = m.i32(0);
        let one = m.i32(1);
        let Op::Phi(ref mut incoming) = m.insts[m.blocks[join].phis[0] as usize].op else {
            unreachable!()
        };
        incoming.push((one, extra));
        let gate = m.cmp(skip, pred::EQ, zero, one);
        m.blocks[skip].term = Some(Term::CondBr(gate, join, extra));
        m.terminate(extra, Term::Br(join));

        let Some(Term::CondBr(before, ..)) = m.blocks[body].term else {
            unreachable!()
        };
        assert!(!m.fold_ped_search());
        assert!(matches!(m.blocks[body].term, Some(Term::CondBr(after, ..)) if after == before));
    }

    #[test]
    fn the_fold_preserves_exit_phis_and_join_values_used_after_the_search() {
        let (mut m, [skip, _, _, exit]) = searches(true);
        let Some(Term::Br(join)) = m.blocks[skip].term else {
            unreachable!()
        };
        let i32t = m.int(32);
        let z = m.i32(0);
        let p = m.phi(exit, i32t);
        let tree = m.dominator_tree();
        let expected: Vec<_> = tree.preds[exit].iter().map(|&from| (z, from)).collect();
        m.set_phi(p, expected.clone());
        let record = V::Inst(m.blocks[join].phis[0]);
        let one = m.i32(1);
        let sum = m.bin(exit, Bin::Add, record, one);
        assert!(m.fold_ped_search());
        assert!(matches!(m.blocks[skip].term, Some(Term::Br(b)) if b == join));
        let V::Inst(phi) = p else { unreachable!() };
        let Op::Phi(incoming) = &m.insts[phi as usize].op else {
            unreachable!()
        };
        assert_eq!(incoming, &expected);
        let V::Inst(add) = sum else { unreachable!() };
        assert!(matches!(m.insts[add as usize].op, Op::Bin(Bin::Add, v, _) if v == record));
    }
}
