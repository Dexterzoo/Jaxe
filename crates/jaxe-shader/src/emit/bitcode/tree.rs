//! Split joins, by DexterZoo.
//!
//! `JAXE_SPLIT_JOINS` ([`crate::emit::split_joins`]): a program whose branches leave a decision
//! tree sideways gets its nested ifs back.
//!
//! The console's compiler threads its jumps: a trilinear fetch of eight corners that each may
//! be missing becomes one tree of tests whose arms jump into each other's code, and hundreds
//! of jumps meet in one block (CS 39f0e9aeb156a61c: 222, 211 and 179 ways into three blocks).
//! The console runs that as it is. The AMD compiler of the PC driver takes nested ifs and
//! loops only: for the rest it gives each target a number, joins all the ways behind one
//! block that compares the number with 0, 1, 2, ... and carries every value any target needs
//! through it (256 VGPRs, scratch, chains of up to 300 compares; the console has 49 VGPRs).
//!
//! Here, after the clean-up, and in two steps:
//! - A join is in the nested form where every way from the block above all its ways in
//!   ([`Module::analyze`]'s immediate dominator) passes through it. A join that is not is
//!   split: each set of ways in that does have such a block above gets a copy of its own.
//! - Where that would copy too much ([`BUDGET`]), because a tree is left for several large
//!   joins at once, all the ways out of the tree first meet in one new block, with the
//!   number of the join they go to, and that block goes on by the number.
//!
//! Exact: on each way through the program the same instructions run in the same order on the
//! same values. A join is split only where every lane of the wave that gets to it comes the
//! same way (no branch that varies between the lanes ([`super::uniform`]) reaches it on both
//! sides up to where they meet, and no loop is left for it in different iterations), and a hub
//! holds no such branch, so the wave operations see the lanes they saw, and no lane
//! waits at a barrier for another that runs another copy. Loop headers are never split.

use std::collections::HashMap;

use super::pairs::idoms;
use super::{
    Attr, Inst, Module, Op, Term, TypeDef, V, for_each_operand, map_operands, pred, successors,
};

/// Copied instructions at most, against the program's own.
const BUDGET: usize = 2;
/// And at most this many whatever its size.
const MOST: usize = 24_000;
/// Hubs (blocks all ways out of a tree meet in) made at most.
const HUBS: usize = 8;
/// Joins one hub goes on to, at most.
const WAYS: usize = 8;

const NONE: usize = usize::MAX;

/// A block of the split program: which block it is a copy of, the ways in (node, which of its
/// two branch targets), and the node right above all of them.
struct Node {
    of: usize,
    ins: Vec<(usize, usize)>,
    idom: usize,
    depth: usize,
}

/// The program as it stands: order, ways in, post-dominators.
struct Shape {
    rpo: Vec<usize>,
    order: Vec<usize>,
    preds: Vec<Vec<usize>>,
    idom: Vec<usize>,
    /// Interval numbers in the post-dominator tree: `a` post-dominates `b` where
    /// `pin[a] <= pin[b] && pout[b] <= pout[a]`.
    pin: Vec<usize>,
    pout: Vec<usize>,
    header: Vec<bool>,
}

impl Shape {
    fn post_dominates(&self, a: usize, b: usize) -> bool {
        self.pin[a] != NONE
            && self.pin[b] != NONE
            && self.pin[a] <= self.pin[b]
            && self.pout[b] <= self.pout[a]
    }
    fn dominates(&self, a: usize, mut b: usize) -> bool {
        loop {
            if a == b {
                return true;
            }
            if b == 0 || self.idom[b] == NONE {
                return false;
            }
            b = self.idom[b];
        }
    }
}

/// Where the lanes of a wave part and meet, by block ([`Module::meets`]).
struct Meets {
    /// Lanes that parted above it may meet here again (both sides of a branch that varies reach
    /// it, up to and with the block they all pass; a way out of a loop lanes leave in different
    /// iterations), or it holds a call that may not be copied: never split.
    fixed: Vec<bool>,
    /// It ends in a branch that varies.
    parts: Vec<bool>,
}

/// What planning the copies gave.
enum Plan {
    /// Nothing to split.
    Nested,
    Copies(Vec<Node>),
    /// Over the budget: the joins that would be copied most.
    TooMany(Vec<usize>),
}

impl Module {
    /// Splits the joins that keep the program from being nested ifs and loops (module notes).
    /// Returns whether the module changed; the caller cleans up after it.
    pub(crate) fn split_joins(&mut self) -> bool {
        // (by block as the program came: a hub is made only where no lanes part, so the blocks
        // made here are for the whole wave)
        let Meets { fixed, parts } = self.meets();
        let Some(mut shape) = self.shape() else {
            return false;
        };
        let size: usize = shape.rpo.iter().map(|&b| self.blocks[b].body.len()).sum();
        let budget = (size * BUDGET).min(MOST);
        let mut hubs = 0usize;
        // (what it was, where this cannot be done after all)
        let was = (self.blocks.clone(), self.insts.clone());
        let nodes = loop {
            match self.plan(&shape, &fixed, budget) {
                Plan::Nested if hubs == 0 => return false,
                // (a hub alone still needs the values made before it carried through it)
                Plan::Nested => match self.plan_all(&shape) {
                    Some(nodes) => break nodes,
                    None => {
                        (self.blocks, self.insts) = was;
                        return false;
                    }
                },
                Plan::Copies(nodes) => break nodes,
                Plan::TooMany(joins) => {
                    let hub = if hubs < HUBS {
                        self.hub(&shape, &fixed, &parts, &joins)
                    } else {
                        None
                    };
                    let Some(hub) = hub else {
                        (self.blocks, self.insts) = was;
                        return false;
                    };
                    self.make_hub(&hub);
                    hubs += 1;
                    let Some(s) = self.shape() else {
                        (self.blocks, self.insts) = was;
                        return false;
                    };
                    shape = s;
                }
            }
        };
        if !self.rebuild(&shape, &nodes) {
            (self.blocks, self.insts) = was;
            return false;
        }
        true
    }

    /// [`Self::split_joins`]; in test builds with the program run before and after.
    pub(crate) fn split_side_joins(&mut self) -> bool {
        #[cfg(test)]
        return self.split_joins_checked();
        #[cfg(not(test))]
        self.split_joins()
    }

    /// Where the lanes of a wave part and meet ([`Meets`]).
    fn meets(&self) -> Meets {
        let n = self.blocks.len();
        let u = self.uniformity();
        let (mut fixed, mut parts) = (vec![false; n], vec![false; n]);
        let mut back: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        let reached = self.reached();
        for b in (0..n).filter(|&b| reached[b]) {
            let s = successors(self.blocks[b].term);
            if s.is_empty() {
                back[n].push(b);
            }
            for &t in s.iter() {
                back[t].push(b);
            }
        }
        let ipdom = idoms(&back, n);
        // The blocks several of `from` reach before all their ways meet at `meet`, and that one.
        let mut keep = |from: &[usize], again: usize, meet: usize| {
            let mut ways = vec![0u8; n];
            for &s in from {
                let mut seen = vec![false; n];
                let mut work = vec![s];
                while let Some(x) = work.pop() {
                    if x == again || x == meet || seen[x] {
                        continue;
                    }
                    seen[x] = true;
                    ways[x] = ways[x].saturating_add(1);
                    work.extend(successors(self.blocks[x].term).iter().copied());
                }
            }
            for x in 0..n {
                fixed[x] |= ways[x] > 1 || x == meet;
            }
        };
        for b in (0..n).filter(|&b| reached[b]) {
            if let Some(Term::CondBr(c, t, f)) = self.blocks[b].term
                && t != f
                && u.varies_at(c, b)
            {
                parts[b] = true;
                keep(&[t, f], b, ipdom[b]);
            }
        }
        // (lanes that left a loop in different iterations, by whichever way out)
        let apart = u.apart_exits(self);
        for outs in &apart {
            let mut meet = outs[0];
            while meet < n
                && !outs.iter().all(|&o| {
                    let mut x = o;
                    while x != meet && x < n && ipdom[x] != NONE && ipdom[x] != x {
                        x = ipdom[x];
                    }
                    x == meet
                })
            {
                meet = if ipdom[meet] == NONE { n } else { ipdom[meet] };
            }
            keep(outs, NONE, meet);
        }
        for &o in apart.iter().flatten() {
            fixed[o] = true;
        }
        for b in (0..n).filter(|&b| reached[b]) {
            fixed[b] |= self.blocks[b].body.iter().any(|&i| {
                matches!(&self.insts[i as usize].op, Op::Call(f, _)
                    if self.funcs[*f as usize].attr == Some(Attr::NoDuplicate))
            });
        }
        Meets { fixed, parts }
    }

    /// `None` for a loop with two ways in.
    fn shape(&self) -> Option<Shape> {
        let n = self.blocks.len();
        if n == 0 {
            return None;
        }
        let (rpo, preds, idom) = self.analyze();
        let mut order = vec![NONE; n];
        for (k, &b) in rpo.iter().enumerate() {
            order[b] = k;
        }
        let mut s = Shape {
            rpo,
            order,
            preds,
            idom,
            pin: vec![NONE; n],
            pout: vec![NONE; n],
            header: vec![false; n],
        };
        let mut back: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        for &b in &s.rpo {
            let to = successors(self.blocks[b].term);
            if to.is_empty() {
                back[n].push(b);
            }
            for &t in to.iter() {
                back[t].push(b);
                if s.order[t] <= s.order[b] {
                    if !s.dominates(t, b) {
                        return None;
                    }
                    s.header[t] = true;
                }
            }
        }
        let up = idoms(&back, n);
        let mut down = vec![Vec::new(); n + 1];
        for &b in &s.rpo {
            if up[b] != NONE {
                down[up[b]].push(b);
            }
        }
        let mut clock = 0;
        let mut stack = vec![(n, 0usize)];
        while let Some(top) = stack.last_mut() {
            let (b, k) = *top;
            top.1 += 1;
            if k == 0 && b < n {
                s.pin[b] = clock;
                clock += 1;
            }
            match down[b].get(k) {
                Some(&c) => stack.push((c, 0)),
                None => {
                    if b < n {
                        s.pout[b] = clock;
                        clock += 1;
                    }
                    stack.pop();
                }
            }
        }
        Some(s)
    }

    /// Every block once, as it is.
    fn plan_all(&self, s: &Shape) -> Option<Vec<Node>> {
        match self.plan_with(s, None, usize::MAX) {
            Plan::Copies(n) => Some(n),
            _ => None,
        }
    }

    fn plan(&self, s: &Shape, fixed: &[bool], budget: usize) -> Plan {
        self.plan_with(s, Some(fixed), budget)
    }

    fn plan_with(&self, s: &Shape, fixed: Option<&[bool]>, budget: usize) -> Plan {
        let n = self.blocks.len();
        let mut nodes: Vec<Node> = Vec::with_capacity(s.rpo.len() * 2);
        let mut copies: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut spent = 0usize;
        // Per join split: its copies.
        let mut split: Vec<(usize, usize)> = Vec::new();
        for &b in &s.rpo {
            if b == 0 {
                nodes.push(Node {
                    of: 0,
                    ins: Vec::new(),
                    idom: 0,
                    depth: 0,
                });
                copies[0].push(0);
                continue;
            }
            let mut ins: Vec<(usize, usize)> = Vec::new();
            let mut from: Vec<usize> = s.preds[b]
                .iter()
                .copied()
                .filter(|&p| s.order[p] < s.order[b])
                .collect();
            from.sort_unstable();
            from.dedup();
            for p in from {
                let to = successors(self.blocks[p].term);
                for &pn in &copies[p] {
                    for (slot, _) in to.iter().enumerate().filter(|&(_, &t)| t == b) {
                        ins.push((pn, slot));
                    }
                }
            }
            let may = fixed.is_some_and(|f| !s.header[b] && !f.get(b).copied().unwrap_or(false));
            let groups: Vec<Vec<(usize, usize)>> = if !may || ins.len() < 2 {
                vec![ins]
            } else {
                // The ways in by the highest block above each from which every way passes here.
                let mut at: HashMap<usize, usize> = HashMap::new();
                let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
                let mut top_of: HashMap<usize, usize> = HashMap::new();
                for e in ins {
                    let mut x = e.0;
                    let mut walked = Vec::new();
                    let top = loop {
                        if let Some(&t) = top_of.get(&x) {
                            break t;
                        }
                        walked.push(x);
                        let above = nodes[x].idom;
                        if !s.post_dominates(b, nodes[x].of) {
                            // (this way in alone)
                            break NONE;
                        }
                        if above == x || !s.post_dominates(b, nodes[above].of) {
                            break x;
                        }
                        x = above;
                    };
                    if top == NONE {
                        groups.push(vec![e]);
                        continue;
                    }
                    for w in walked {
                        top_of.insert(w, top);
                    }
                    let g = *at.entry(top).or_insert_with(|| {
                        groups.push(Vec::new());
                        groups.len() - 1
                    });
                    groups[g].push(e);
                }
                groups
            };
            if groups.len() > 1 {
                split.push((b, groups.len()));
                spent += (groups.len() - 1) * (self.blocks[b].body.len() + 1);
            }
            for ins in groups {
                let mut d = ins[0].0;
                for &(p, _) in &ins[1..] {
                    let mut y = p;
                    while d != y {
                        if nodes[d].depth >= nodes[y].depth {
                            d = nodes[d].idom;
                        } else {
                            y = nodes[y].idom;
                        }
                    }
                }
                let depth = nodes[d].depth + 1;
                copies[b].push(nodes.len());
                nodes.push(Node {
                    of: b,
                    ins,
                    idom: d,
                    depth,
                });
            }
            if spent > budget {
                let most = split.iter().map(|x| x.1).max().unwrap_or(0);
                return Plan::TooMany(
                    split
                        .into_iter()
                        .filter(|&(_, k)| k * 4 >= most)
                        .map(|x| x.0)
                        .collect(),
                );
            }
        }
        if split.is_empty() && fixed.is_some() {
            return Plan::Nested;
        }
        Plan::Copies(nodes)
    }
}

/// A block all the ways out of a tree meet in.
struct HubPlan {
    /// The ways out: block, which branch target, and the index in `targets`.
    outs: Vec<(usize, usize, usize)>,
    /// The joins it goes on to, with how many ways lead to each.
    targets: Vec<(usize, usize)>,
}

impl Module {
    /// Where a hub lifts the copying of `joins`: the tree under the block above the one most
    /// ways lead to, up to the first of `joins` on each way.
    fn hub(&self, s: &Shape, fixed: &[bool], parts: &[bool], joins: &[usize]) -> Option<HubPlan> {
        let n = self.blocks.len();
        let mut tried: Vec<usize> = joins.to_vec();
        tried.sort_by_key(|&j| (std::cmp::Reverse(s.preds[j].len()), s.order[j]));
        for &j in tried.iter().take(8) {
            if s.preds[j].len() < 4 {
                continue;
            }
            let d = s.idom[j];
            // What lies behind the joins.
            let mut behind = vec![false; n];
            let mut work: Vec<usize> = joins
                .iter()
                .copied()
                .filter(|&x| {
                    s.dominates(d, x) && x != d && s.preds[x].len() * 4 >= s.preds[j].len()
                })
                .collect();
            while let Some(x) = work.pop() {
                if std::mem::replace(&mut behind[x], true) {
                    continue;
                }
                for &t in successors(self.blocks[x].term).iter() {
                    if s.order[t] > s.order[x] {
                        work.push(t);
                    }
                }
            }
            let inside: Vec<usize> = s
                .rpo
                .iter()
                .copied()
                .filter(|&x| !behind[x] && s.dominates(d, x))
                .collect();
            let mut is_in = vec![false; n];
            for &x in &inside {
                is_in[x] = true;
            }
            let mut outs = Vec::new();
            let mut targets: Vec<(usize, usize)> = Vec::new();
            let mut fits = true;
            for &x in &inside {
                // (a loop, or lanes that part inside: left alone)
                fits &= !s.header[x] || x == d;
                fits &= !fixed.get(x).copied().unwrap_or(false);
                fits &= !parts.get(x).copied().unwrap_or(false);
                let to = successors(self.blocks[x].term);
                fits &= !to.is_empty() && !(to.len() == 2 && to[0] == to[1]);
                for (slot, &t) in to.iter().enumerate() {
                    if is_in[t] && t != d {
                        continue;
                    }
                    fits &= s.order[t] > s.order[x];
                    let k = targets.iter().position(|y| y.0 == t).unwrap_or_else(|| {
                        targets.push((t, 0));
                        targets.len() - 1
                    });
                    targets[k].1 += 1;
                    outs.push((x, slot, k));
                }
            }
            fits &= targets
                .iter()
                .all(|&(t, _)| !fixed.get(t).copied().unwrap_or(false));
            if fits && targets.len() >= 2 && targets.len() <= WAYS && outs.len() >= 4 {
                return Some(HubPlan { outs, targets });
            }
        }
        None
    }

    fn make_hub(&mut self, hub: &HubPlan) {
        let i32t = self.int(32);
        let k = hub.targets.len();
        // The hub, then one more test per join after the second.
        let steps: Vec<usize> = (0..k - 1).map(|_| self.new_block()).collect();
        let at = steps[0];
        // Each way out gets a block of its own (one block may have two).
        let ways: Vec<usize> = hub
            .outs
            .iter()
            .map(|&(x, slot, _)| {
                let e = self.new_block();
                self.terminate(e, Term::Br(at));
                self.blocks[x].term = match self.blocks[x].term {
                    Some(Term::Br(_)) => Some(Term::Br(e)),
                    Some(Term::CondBr(c, _, f)) if slot == 0 => Some(Term::CondBr(c, e, f)),
                    Some(Term::CondBr(c, t, _)) => Some(Term::CondBr(c, t, e)),
                    other => other,
                };
                e
            })
            .collect();
        let number = self.phi(at, i32t);
        let numbers: Vec<V> = (0..k).map(|x| self.i32(x as u32)).collect();
        self.set_phi(
            number,
            hub.outs
                .iter()
                .zip(&ways)
                .map(|(&(_, _, t), &e)| (numbers[t], e))
                .collect(),
        );
        for (t, &(x, _)) in hub.targets.iter().enumerate() {
            let last = steps[t.min(k - 2)];
            for p in self.blocks[x].phis.clone() {
                let ty = self.insts[p as usize].ty;
                let Op::Phi(old) = self.insts[p as usize].op.clone() else {
                    continue;
                };
                let none = self.undef(ty);
                let through = self.phi(at, ty);
                let mut gone: Vec<usize> = Vec::new();
                let incoming = hub
                    .outs
                    .iter()
                    .zip(&ways)
                    .map(|(&(from, _, to), &e)| {
                        if to != t {
                            return (none, e);
                        }
                        gone.push(from);
                        let v = old.iter().find(|y| y.1 == from).map_or(none, |y| y.0);
                        (v, e)
                    })
                    .collect();
                self.set_phi(through, incoming);
                let mut new: Vec<(V, usize)> =
                    old.into_iter().filter(|y| !gone.contains(&y.1)).collect();
                new.push((through, last));
                self.insts[p as usize].op = Op::Phi(new);
            }
        }
        for (t, &b) in steps.iter().enumerate() {
            let c = self.cmp(b, pred::EQ, number, numbers[t]);
            let next = steps.get(t + 1).copied().unwrap_or(hub.targets[k - 1].0);
            self.terminate(b, Term::CondBr(c, hub.targets[t].0, next));
        }
    }

    /// Writes the planned program: copies the blocks, and gives each read the value of its
    /// own way (a phi where several meet). `false`, with the module half written, where a value
    /// that is no number (a handle, a read's whole result) would have to meet another: DXIL has
    /// no phi of those.
    fn rebuild(&mut self, s: &Shape, nodes: &[Node]) -> bool {
        let n = self.blocks.len();
        let mut made_in = vec![NONE; self.insts.len()];
        for &b in &s.rpo {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                made_in[i as usize] = b;
            }
        }
        let old: Vec<super::Block> = self.blocks.clone();
        // (the first copy of a block rewrites its instructions in place)
        let code = self.insts.clone();
        let mut block = vec![NONE; nodes.len()];
        let mut copies: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (k, node) in nodes.iter().enumerate() {
            block[k] = if copies[node.of].is_empty() {
                node.of
            } else {
                self.new_block()
            };
            copies[node.of].push(k);
        }
        // All ways in, loops' ways back with them.
        let mut ins: Vec<Vec<(usize, usize)>> = nodes.iter().map(|x| x.ins.clone()).collect();
        for &b in s.rpo.iter().filter(|&&b| s.header[b]) {
            for &p in s.preds[b].iter().filter(|&&p| s.order[p] >= s.order[b]) {
                for &pn in &copies[p] {
                    for (slot, _) in successors(old[p].term)
                        .iter()
                        .enumerate()
                        .filter(|&(_, &t)| t == b)
                    {
                        if !ins[copies[b][0]].contains(&(pn, slot)) {
                            ins[copies[b][0]].push((pn, slot));
                        }
                    }
                }
            }
        }
        let mut r = Reads {
            nodes,
            ins: &ins,
            made_in: &made_in,
            made: vec![HashMap::new(); nodes.len()],
            above: HashMap::new(),
            joined: HashMap::new(),
            open: Vec::new(),
            refused: false,
        };
        // (phi, node, what it was): filled once every copy is made
        let mut phis: Vec<(u32, usize, u32)> = Vec::new();
        for (k, node) in nodes.iter().enumerate() {
            let (b, to) = (node.of, block[k]);
            let first = copies[b][0] == k;
            let was = &old[b];
            self.blocks[to].phis.clear();
            self.blocks[to].body.clear();
            for &p in &was.phis {
                if let [(from, _)] = ins[k][..] {
                    let Op::Phi(inc) = &self.insts[p as usize].op else {
                        continue;
                    };
                    let v = inc.iter().find(|y| y.1 == nodes[from].of).map(|y| y.0);
                    let ty = self.insts[p as usize].ty;
                    let v = match v {
                        Some(v) => r.at(self, &block, v, from),
                        None => self.undef(ty),
                    };
                    r.made[k].insert(p, v);
                } else {
                    let ty = self.insts[p as usize].ty;
                    let V::Inst(q) = self.phi(to, ty) else {
                        unreachable!()
                    };
                    phis.push((q, k, p));
                    r.made[k].insert(p, V::Inst(q));
                }
            }
            for &i in &was.body {
                let Inst { ty, mut op, flags } = code[i as usize].clone();
                map_operands(&mut op, |v| *v = r.at(self, &block, *v, k));
                if first {
                    self.insts[i as usize].op = op;
                    self.blocks[to].body.push(i);
                } else {
                    let V::Inst(q) = self.push(to, ty, op) else {
                        unreachable!()
                    };
                    self.insts[q as usize].flags = flags;
                    r.made[k].insert(i, V::Inst(q));
                }
            }
        }
        // Where each node goes: the copy that has this way in.
        let mut goes: HashMap<(usize, usize), usize> = HashMap::new();
        for (k, ways) in ins.iter().enumerate() {
            for &e in ways {
                goes.insert(e, block[k]);
            }
        }
        for (k, node) in nodes.iter().enumerate() {
            let term = match old[node.of].term {
                Some(Term::Br(_)) => Some(Term::Br(goes[&(k, 0)])),
                Some(Term::CondBr(c, ..)) => {
                    let c = r.at(self, &block, c, k);
                    Some(Term::CondBr(c, goes[&(k, 0)], goes[&(k, 1)]))
                }
                other => other,
            };
            self.blocks[block[k]].term = term;
        }
        for (q, k, p) in phis {
            let Op::Phi(was) = self.insts[p as usize].op.clone() else {
                continue;
            };
            let ty = self.insts[p as usize].ty;
            let mut inc = Vec::with_capacity(ins[k].len());
            for &(from, _) in &ins[k] {
                let v = match was.iter().find(|y| y.1 == nodes[from].of) {
                    Some(&(v, _)) => r.at(self, &block, v, from),
                    None => self.undef(ty),
                };
                inc.push((v, block[from]));
            }
            self.insts[q as usize].op = Op::Phi(inc);
        }
        while let Some((q, k, i)) = r.open.pop() {
            let mut inc = Vec::with_capacity(ins[k].len());
            for &(from, _) in &ins[k] {
                inc.push((r.at(self, &block, V::Inst(i), from), block[from]));
            }
            self.insts[q as usize].op = Op::Phi(inc);
        }
        if r.refused {
            return false;
        }
        debug_assert!(self.reads_are_made());
        true
    }

    /// Every read is of a value made above it (debug builds).
    pub(super) fn reads_are_made(&self) -> bool {
        let (rpo, _, idom) = self.analyze();
        let mut at = vec![(NONE, 0usize); self.insts.len()];
        for &b in &rpo {
            for (k, &i) in self.blocks[b]
                .phis
                .iter()
                .chain(&self.blocks[b].body)
                .enumerate()
            {
                at[i as usize] = (b, k);
            }
        }
        let above = |v: V, b: usize, k: usize| {
            let V::Inst(i) = v else { return true };
            let (d, dk) = at[i as usize];
            if d == b {
                return dk < k;
            }
            let mut x = b;
            while x != 0 && idom[x] != NONE {
                x = idom[x];
                if x == d {
                    return true;
                }
            }
            false
        };
        rpo.iter().all(|&b| {
            let blk = &self.blocks[b];
            blk.phis.iter().all(|&p| match &self.insts[p as usize].op {
                Op::Phi(inc) => inc.iter().all(|&(v, from)| above(v, from, NONE)),
                _ => false,
            }) && blk.body.iter().enumerate().all(|(k, &i)| {
                let mut ok = true;
                for_each_operand(&self.insts[i as usize].op, |v| {
                    ok &= above(v, b, blk.phis.len() + k)
                });
                ok
            }) && match blk.term {
                Some(Term::CondBr(c, ..)) => above(c, b, NONE),
                _ => true,
            }
        })
    }
}

/// Which value a read gets in the split program.
struct Reads<'a> {
    nodes: &'a [Node],
    ins: &'a [Vec<(usize, usize)>],
    made_in: &'a [usize],
    /// Per node: what stands there for an instruction of the program as it was.
    made: Vec<HashMap<u32, V>>,
    /// (node, block) to the copy of the block above the node, or `NONE`.
    above: HashMap<(usize, usize), usize>,
    /// (node, instruction) to the phi made for it there.
    joined: HashMap<(usize, u32), V>,
    /// Phis still to be filled: phi, node, instruction.
    open: Vec<(u32, usize, u32)>,
    /// A value that is no number would need a phi.
    refused: bool,
}

impl Reads<'_> {
    /// Value `v` of the program as it was, as node `k` (its end) sees it.
    fn at(&mut self, m: &mut Module, block: &[usize], v: V, k: usize) -> V {
        let V::Inst(i) = v else { return v };
        let Some(&d) = self.made_in.get(i as usize) else {
            return v;
        };
        if d == NONE {
            return v;
        }
        let found = match self.above.get(&(k, d)) {
            Some(&f) => f,
            None => {
                let mut x = k;
                let mut walked = Vec::new();
                let f = loop {
                    if self.nodes[x].of == d {
                        break x;
                    }
                    if let Some(&f) = self.above.get(&(x, d)) {
                        break f;
                    }
                    walked.push(x);
                    if x == self.nodes[x].idom {
                        break NONE;
                    }
                    x = self.nodes[x].idom;
                };
                for w in walked {
                    self.above.insert((w, d), f);
                }
                f
            }
        };
        if found != NONE {
            return self.made[found].get(&i).copied().unwrap_or(v);
        }
        // No copy above: the nearest join above holds what each of its ways in has.
        let mut x = k;
        while self.ins[x].len() < 2 {
            if x == self.nodes[x].idom {
                let ty = m.insts[i as usize].ty;
                return m.undef(ty);
            }
            x = self.nodes[x].idom;
        }
        if let Some(&p) = self.joined.get(&(x, i)) {
            return p;
        }
        let ty = m.insts[i as usize].ty;
        if !matches!(
            m.types[ty.0 as usize],
            TypeDef::Int(_) | TypeDef::Half | TypeDef::Float | TypeDef::Double
        ) {
            self.refused = true;
            return m.undef(ty);
        }
        let p = m.phi(block[x], ty);
        let V::Inst(q) = p else { unreachable!() };
        self.joined.insert((x, i), p);
        self.open.push((q, x, i));
        p
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Bin, Const};
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    /// A value of the test run: an integer the program states, or what some operations on
    /// some values gave (their hash).
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    enum Val {
        Int(i64),
        Made(u64),
    }

    fn hash(x: impl Hash) -> u64 {
        let mut h = DefaultHasher::new();
        x.hash(&mut h);
        h.finish()
    }

    impl Module {
        /// Runs the program for one lane on values nobody interprets: each operation gives the
        /// hash of itself and its operands, each call also of how many ran before it, each
        /// branch goes by a bit of its condition (`odds`: of 8, how often it holds). Gives a
        /// hash per call, store or atomic run, in order: the same for two programs that run the
        /// same instructions on the same values.
        fn run(&self, seed: u64, odds: u64, calls: usize, steps: usize) -> Vec<u64> {
            let mut vals: Vec<Option<Val>> = vec![None; self.insts.len()];
            let mut trace = Vec::new();
            let (mut b, mut from) = (0usize, NONE);
            let get = |vals: &[Option<Val>], v: V| match v {
                V::Inst(i) => vals[i as usize].expect("read before it is made"),
                V::Const(i) => match &self.consts[i as usize] {
                    (_, Const::Int(x)) => Val::Int(*x),
                    (t, c) => Val::Made(hash((t.0, format!("{c:?}")))),
                },
                V::Global(g) => Val::Made(hash(("global", g))),
                V::Func(f) => Val::Made(hash(("func", f))),
            };
            for _ in 0..steps {
                let blk = &self.blocks[b];
                let incoming: Vec<(u32, Option<Val>)> = blk
                    .phis
                    .iter()
                    .map(|&p| {
                        let Op::Phi(inc) = &self.insts[p as usize].op else {
                            panic!()
                        };
                        let v = inc
                            .iter()
                            .find(|x| x.1 == from)
                            .expect("a way in without a value")
                            .0;
                        // (a phi nothing reads on this way may hold nothing)
                        let v = match v {
                            V::Inst(i) => vals[i as usize],
                            v => Some(get(&vals, v)),
                        };
                        (p, v)
                    })
                    .collect();
                for (p, v) in incoming {
                    vals[p as usize] = v;
                }
                for &i in &blk.body {
                    let inst = &self.insts[i as usize];
                    let mut operands = Vec::new();
                    for_each_operand(&inst.op, |v| operands.push(get(&vals, v)));
                    let (kind, acts) = match &inst.op {
                        Op::Bin(o, ..) => (hash(("bin", *o as u8)), false),
                        Op::Cast(o, _) => (hash(("cast", *o as u8, inst.ty.0)), false),
                        Op::Cmp(o, ..) => (hash(("cmp", *o)), false),
                        Op::Select(..) => (hash("select"), false),
                        Op::Extract(_, k) => (hash(("extract", k)), false),
                        Op::Call(f, _) => (hash(("call", f)), true),
                        Op::Gep(..) => (hash("gep"), false),
                        Op::Load(_) => (hash("load"), true),
                        Op::Store(..) => (hash("store"), true),
                        Op::AtomicRmw(o, ..) => (hash(("atomic", *o as u8)), true),
                        Op::CmpXchg(..) => (hash("cmpxchg"), true),
                        Op::Phi(_) => panic!("a phi in a body"),
                    };
                    let v = match (&inst.op, &operands[..]) {
                        (Op::Cmp(pred::EQ, ..), [Val::Int(a), Val::Int(b)]) => {
                            Val::Int(-i64::from(a == b))
                        }
                        _ if acts => Val::Made(hash((kind, &operands, trace.len()))),
                        _ => Val::Made(hash((kind, &operands))),
                    };
                    vals[i as usize] = Some(v);
                    if acts {
                        trace.push(hash(v));
                        if trace.len() >= calls {
                            return trace;
                        }
                    }
                }
                let next = match blk.term.expect("ends") {
                    Term::Ret => return trace,
                    Term::Br(t) => t,
                    Term::CondBr(c, t, f) => {
                        let holds = match get(&vals, c) {
                            Val::Int(x) => x != 0,
                            Val::Made(h) => hash((h, seed)) % 8 < odds,
                        };
                        if holds { t } else { f }
                    }
                };
                from = b;
                b = next;
            }
            trace
        }

        /// [`Self::split_joins`], with the program run before and after on the same values.
        pub(in crate::emit) fn split_joins_checked(&mut self) -> bool {
            self.split_joins_over(240, 32, 2_000)
        }

        fn split_joins_over(&mut self, lanes: u64, waves: u64, steps: usize) -> bool {
            let runs = |m: &Module| -> Vec<Vec<u64>> {
                (0..lanes)
                    .map(|s| m.run(s, 1 + s % 7, 400, 20_000))
                    .collect()
            };
            let before = runs(self);
            let together = self.wave_runs(waves, steps);
            if !self.split_joins() {
                assert!(before == runs(self), "left as it was, and changed");
                return false;
            }
            if let Err(why) = same_waves(&together, &self.wave_runs(waves, steps)) {
                panic!("{why}");
            }
            assert!(self.reads_are_made());
            for (s, (a, b)) in before.iter().zip(runs(self)).enumerate() {
                // (a run ends by its steps too, and a hub takes some)
                let k = a.len().min(b.len());
                assert!(k > 0 || a.len() == b.len(), "run {s}");
                assert!(a[..k] == b[..k], "run {s} differs");
            }
            true
        }

        /// The joins ([`Plan`]) nested ifs cannot have that may be split.
        fn joins_left(&self) -> bool {
            let fixed = self.meets().fixed;
            !matches!(
                self.plan(&self.shape().expect("natural loops"), &fixed, usize::MAX),
                Plan::Nested
            )
        }
    }

    struct Made {
        m: Module,
        call: V,
        cond: V,
        i32t: super::super::Ty,
    }

    fn module() -> Made {
        let mut m = Module::default();
        let (i32t, i1) = (m.int(32), m.int(1));
        let void = m.void();
        let fty = m.func_ty(i32t, vec![i32t]);
        m.ptr(fty);
        // (read at a uniform place: uniform)
        let call = m.function(
            "dx.op.waveReadLaneFirst.i32",
            fty,
            Some(Attr::ReadOnly),
            false,
        );
        let cty = m.func_ty(i1, vec![i32t]);
        m.ptr(cty);
        let cond = m.function("dx.op.waveAnyTrue", cty, Some(Attr::ReadNone), false);
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        m.function("main", main_ty, None, true);
        Made {
            m,
            call,
            cond,
            i32t,
        }
    }

    /// The lanes of one wave, run together ([`Module::run_wave`]).
    struct Wave<'a> {
        m: &'a Module,
        seed: u64,
        odds: u64,
        ipdom: Vec<usize>,
        vals: Vec<[Option<Val>; LANES]>,
        from: [usize; LANES],
        /// Per lane: what each acting instruction gave, and the lanes it ran with.
        trace: [Vec<(u64, u8)>; LANES],
        steps: usize,
    }

    const LANES: usize = 8;

    impl Wave<'_> {
        fn get(&self, v: V, lane: usize) -> Val {
            match v {
                V::Inst(i) => self.vals[i as usize][lane].expect("read before it is made"),
                V::Const(i) => match &self.m.consts[i as usize] {
                    (_, Const::Int(x)) => Val::Int(*x),
                    (t, c) => Val::Made(hash((t.0, format!("{c:?}")))),
                },
                V::Global(g) => Val::Made(hash(("global", g))),
                V::Func(f) => Val::Made(hash(("func", f))),
            }
        }

        /// Runs `mask`'s lanes from block `b` until they meet at `stop`; `false` at the end
        /// of the steps.
        fn go(&mut self, mut b: usize, mask: u8, stop: usize) -> bool {
            let lanes: Vec<usize> = (0..LANES).filter(|l| mask >> l & 1 != 0).collect();
            while b != stop {
                if self.steps == 0 {
                    return false;
                }
                self.steps -= 1;
                let m = self.m;
                let blk = &m.blocks[b];
                for &l in &lanes {
                    let new: Vec<(u32, Option<Val>)> = blk
                        .phis
                        .iter()
                        .map(|&p| {
                            let Op::Phi(inc) = &m.insts[p as usize].op else {
                                panic!()
                            };
                            let v = inc
                                .iter()
                                .find(|x| x.1 == self.from[l])
                                .expect("a way in")
                                .0;
                            let v = match v {
                                V::Inst(i) => self.vals[i as usize][l],
                                v => Some(self.get(v, l)),
                            };
                            (p, v)
                        })
                        .collect();
                    for (p, v) in new {
                        self.vals[p as usize][l] = v;
                    }
                }
                for &i in &blk.body {
                    let inst = &m.insts[i as usize];
                    let own: Vec<Vec<Val>> = lanes
                        .iter()
                        .map(|&l| {
                            let mut all = Vec::new();
                            for_each_operand(&inst.op, |v| all.push(self.get(v, l)));
                            all
                        })
                        .collect();
                    let code = match &inst.op {
                        Op::Call(..) => m.dx_code(i).unwrap_or(-1),
                        _ => -1,
                    };
                    let name = match &inst.op {
                        Op::Call(f, _) => m.funcs[*f as usize].name.as_str(),
                        _ => "",
                    };
                    for (k, &l) in lanes.iter().enumerate() {
                        let x = &own[k];
                        let (v, acts) = match &inst.op {
                            Op::Cmp(pred::EQ, ..)
                                if matches!(x[..], [Val::Int(_), Val::Int(_)]) =>
                            {
                                (Val::Int(-i64::from(x[0] == x[1])), false)
                            }
                            Op::Bin(o, ..) => (Val::Made(hash((1, *o as u8, x))), false),
                            Op::Cast(o, _) => (Val::Made(hash((2, *o as u8, inst.ty.0, x))), false),
                            Op::Cmp(o, ..) => (Val::Made(hash((3, *o, x))), false),
                            Op::Select(..) => (Val::Made(hash((4, x))), false),
                            Op::Extract(_, n) => (Val::Made(hash((5, n, x))), false),
                            Op::Gep(..) => (Val::Made(hash((6, x))), false),
                            // (the first lane's, and which lanes there were)
                            Op::Call(f, _) if code == 118 => {
                                (Val::Made(hash((7, f, &own[0]))), true)
                            }
                            Op::Call(f, _) if name.contains(".wave") || name.contains(".quad") => {
                                let alone = !super::super::uniform::WAVE_WIDE.contains(&code);
                                (
                                    Val::Made(hash((8, f, &own, mask, alone.then_some(l)))),
                                    true,
                                )
                            }
                            Op::Call(f, _) => {
                                let alone = name.contains("hreadId")
                                    || m.funcs[*f as usize].attr == Some(Attr::NoUnwind);
                                (Val::Made(hash((9, f, x, alone.then_some(l)))), true)
                            }
                            _ => (Val::Made(hash((10, x, l))), true),
                        };
                        self.vals[i as usize][l] = Some(v);
                        if acts {
                            self.trace[l].push((hash(v), mask));
                        }
                    }
                }
                let next = |s: &Self, l: usize| match blk.term.expect("ends") {
                    Term::Ret => NONE,
                    Term::Br(t) => t,
                    Term::CondBr(c, t, f) => {
                        let holds = match s.get(c, l) {
                            Val::Int(x) => x != 0,
                            Val::Made(h) => hash((h, s.seed)) % 8 < s.odds,
                        };
                        if holds { t } else { f }
                    }
                };
                let to: Vec<usize> = lanes.iter().map(|&l| next(self, l)).collect();
                for &l in &lanes {
                    self.from[l] = b;
                }
                if to[0] == NONE {
                    return true;
                }
                if to.iter().all(|&x| x == to[0]) {
                    b = to[0];
                    continue;
                }
                let meet = self.ipdom[b];
                let Some(Term::CondBr(_, t, f)) = blk.term else {
                    unreachable!()
                };
                for side in [t, f] {
                    let part = lanes
                        .iter()
                        .zip(&to)
                        .filter(|x| *x.1 == side)
                        .fold(0u8, |a, x| a | 1 << x.0);
                    if !self.go(side, part, meet) {
                        return false;
                    }
                }
                if meet >= m.blocks.len() {
                    return true;
                }
                b = meet;
            }
            true
        }
    }

    impl Module {
        /// Runs the program for a wave whose lanes part at a branch they take differently and
        /// meet again at its immediate post-dominator. Per lane: what each call, load and
        /// store gave and which lanes ran it together.
        fn run_wave(&self, seed: u64, odds: u64, steps: usize) -> [Vec<(u64, u8)>; LANES] {
            let n = self.blocks.len();
            let mut back: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
            let reached = self.reached();
            for b in (0..n).filter(|&b| reached[b]) {
                let s = successors(self.blocks[b].term);
                if s.is_empty() {
                    back[n].push(b);
                }
                for &t in s.iter() {
                    back[t].push(b);
                }
            }
            let mut w = Wave {
                m: self,
                seed,
                odds,
                ipdom: idoms(&back, n),
                vals: vec![[None; LANES]; self.insts.len()],
                from: [NONE; LANES],
                trace: Default::default(),
                steps,
            };
            w.go(0, u8::MAX, NONE);
            w.trace
        }

        fn wave_runs(&self, seeds: u64, steps: usize) -> Vec<[Vec<(u64, u8)>; LANES]> {
            (0..seeds)
                .map(|s| self.run_wave(s, 1 + s % 7, steps))
                .collect()
        }
    }

    /// The same calls on the same values by the same lanes, as far as both runs went.
    fn same_waves(
        a: &[[Vec<(u64, u8)>; LANES]],
        b: &[[Vec<(u64, u8)>; LANES]],
    ) -> Result<(), String> {
        for (s, (a, b)) in a.iter().zip(b).enumerate() {
            for l in 0..LANES {
                let k = a[l].len().min(b[l].len());
                if let Some(x) = (0..k).find(|&x| a[l][x] != b[l][x]) {
                    return Err(format!(
                        "wave run {s}, lane {l}, call {x}: {:x?} then {:x?}",
                        a[l][x], b[l][x]
                    ));
                }
            }
        }
        Ok(())
    }

    /// A graph given by its branches: `'u'` one way for the whole wave, `'v'` each lane its
    /// own, a block with one target jumps, one with none ends. Every block reads the first
    /// lane of a per-lane value and asks which lanes there are.
    fn graph(shape: &[(char, &[usize])]) -> Module {
        let Made {
            mut m,
            call,
            cond,
            i32t,
        } = module();
        let t = m.func_ty(i32t, vec![i32t]);
        let source = m.function("dx.op.threadIdInGroup.i32", t, Some(Attr::ReadNone), false);
        let blocks: Vec<usize> = shape.iter().map(|_| m.new_block()).collect();
        let k95 = m.i32(95);
        let own = m.call(blocks[0], source, vec![k95]);
        for (k, &(kind, to)) in shape.iter().enumerate() {
            let b = blocks[k];
            let kv = m.i32(1000 + k as u32);
            // (the operation's number first, as in DXIL)
            let first = m.i32(118);
            let x = m.bin(b, Bin::Add, own, kv);
            let _ = m.call(b, call, vec![first]);
            let _ = m.call(b, cond, vec![x]);
            match to[..] {
                [] => m.terminate(b, Term::Ret),
                [t] => m.terminate(b, Term::Br(blocks[t])),
                _ => {
                    let v = if kind == 'v' {
                        x
                    } else {
                        let n = m.i32(112);
                        let wide = m.call(b, call, vec![n]);
                        m.bin(b, Bin::Add, wide, kv)
                    };
                    let c = m.cmp(b, pred::IULT, v, kv);
                    m.terminate(b, Term::CondBr(c, blocks[to[0]], blocks[to[1]]));
                }
            }
        }
        m
    }

    /// The block a varying branch's lanes meet in again has two ways in under different
    /// blocks: the wave must still run it once.
    #[test]
    fn the_block_lanes_meet_in_again_is_not_split() {
        // (p, v, w, a, r, s, m, c, end)
        let side: &[(char, &[usize])] = &[
            ('u', &[1, 2]),
            ('u', &[3, 7]),
            ('v', &[3, 4]),
            ('u', &[6]),
            ('u', &[3, 5]),
            ('u', &[6]),
            ('u', &[8]),
            ('u', &[8]),
            ('u', &[]),
        ];
        // (through a loop: d, n, T header, its latch, b, u, t3, Y, Z)
        let through_a_loop: &[(char, &[usize])] = &[
            ('u', &[2, 1]),
            ('u', &[6, 4]),
            ('u', &[3, 7]),
            ('u', &[2]),
            ('v', &[2, 5]),
            ('u', &[7]),
            ('u', &[7, 8]),
            ('u', &[8]),
            ('u', &[]),
        ];
        for shape in [side, through_a_loop] {
            graph(shape).split_joins_checked();
        }
    }

    /// A loop some lanes leave an iteration later than others, by another way out.
    #[test]
    fn the_ways_out_of_a_loop_lanes_leave_apart_stay_one() {
        let mut m = graph(&[
            ('u', &[1]),
            ('v', &[2, 4]),
            ('u', &[5, 3]),
            ('u', &[5, 4]),
            ('u', &[6, 1]),
            ('u', &[7]),
            ('u', &[7]),
            ('u', &[]),
        ]);
        // (lanes that leave in different iterations are one wave again only in what the driver
        // makes of it: told by the plan, not by a run)
        assert!(m.meets().fixed[5]);
        m.split_joins_checked();
    }

    /// A tree the lanes may leave for two different joins gets no hub.
    #[test]
    fn a_tree_lanes_leave_apart_gets_no_hub() {
        // A test per lane (block 1, right below the first) out to A or B, and beside it 58 for
        // the whole wave out to A, B or C in turn; A, B -> Y; C -> Y | Z.
        let (a, b, c, y, z) = (60, 61, 62, 63, 64);
        let outs: Vec<[usize; 2]> = (0..60)
            .map(|k| match k {
                0 => [1, 2],
                1 => [a, b],
                59 => [b, c],
                // (A first: the numbers of A and B then have C's behind them)
                k => [a + (k + 1) % 3, k + 1],
            })
            .collect();
        let mut shape: Vec<(char, &[usize])> = outs
            .iter()
            .enumerate()
            .map(|(k, o)| (if k == 1 { 'v' } else { 'u' }, &o[..]))
            .collect();
        shape.extend([
            ('u', &[63usize][..]),
            ('u', &[63][..]),
            ('u', &[63, 64][..]),
            ('u', &[64][..]),
            ('u', &[][..]),
        ]);
        assert!(shape[c].1 == [y, z] && shape[a].1 == [y]);
        let mut m = graph(&shape);
        // (large joins, so that copying them all is too much)
        let V::Func(f) = m.function(
            "dx.op.waveReadLaneFirst.i32",
            super::super::Ty(0),
            None,
            false,
        ) else {
            unreachable!()
        };
        for j in [a, b, c, y] {
            for _ in 0..16 {
                let k = m.i32(118);
                m.call(j, V::Func(f), vec![k]);
            }
        }
        m.split_joins_checked();
    }

    /// Random graphs, most branches for the whole wave, some per lane (`JAXE_TEST_GRAPHS`: how many).
    #[test]
    fn random_graphs_run_as_before_for_the_wave() {
        let graphs: u32 =
            std::env::var("JAXE_TEST_GRAPHS").map_or(300, |v| v.parse().expect("a number"));
        let mut split = 0;
        for seed in 0..graphs {
            let mut at = 0u64;
            let mut next = |n: u64| {
                at += 1;
                hash((seed, at)) % n
            };
            let n = 6 + next(16) as usize;
            let mut to: Vec<Vec<usize>> = Vec::new();
            for k in 0..n {
                let far = (n - 1 - k) as u64;
                to.push(match far {
                    0 => vec![],
                    _ if next(5) == 0 => vec![k + 1 + next(far.min(4)) as usize],
                    _ => {
                        let t = k + 1 + next(far.min(6)) as usize;
                        // (one in eight goes back, to make loops)
                        let f = if k > 0 && next(8) == 0 {
                            1 + next(k as u64) as usize
                        } else {
                            k + 1 + next(far.min(6)) as usize
                        };
                        if t == f { vec![t] } else { vec![t, f] }
                    }
                });
            }
            let shape: Vec<(char, &[usize])> = to
                .iter()
                .map(|t| (if next(6) == 0 { 'v' } else { 'u' }, &t[..]))
                .collect();
            split += u32::from(graph(&shape).split_joins_over(8, 16, 200));
        }
        println!("{graphs} graphs, {split} split");
        assert!(split > graphs / 20, "{split} split");
    }

    /// `n` tests in a row, each of which may leave for one of two blocks that go on apart.
    fn ladder(n: u32, varying: bool) -> Module {
        let Made {
            mut m,
            call,
            cond,
            i32t,
        } = module();
        let source = {
            let t = m.func_ty(i32t, vec![i32t]);
            m.function("dx.op.threadIdInGroup.i32", t, Some(Attr::ReadNone), false)
        };
        let first = m.new_block();
        let (a, b, end) = (m.new_block(), m.new_block(), m.new_block());
        let own = {
            let k = m.i32(95);
            m.call(first, source, vec![k])
        };
        let (mut at, mut to_a, mut to_b) = (first, Vec::new(), Vec::new());
        let code = m.i32(118);
        let mut x = m.call(first, call, vec![code]);
        for k in 0..n {
            let kv = m.i32(k + 7);
            x = m.bin(at, Bin::Add, x, kv);
            let c = if varying && k == 0 {
                m.cmp(at, pred::EQ, own, kv)
            } else {
                let any = m.i32(113);
                let _ = m.call(at, cond, vec![any]);
                m.cmp(at, pred::EQ, x, kv)
            };
            let (out, next) = (m.new_block(), m.new_block());
            m.terminate(at, Term::CondBr(c, out, next));
            let y = m.call(out, call, vec![x]);
            if k % 2 == 0 {
                m.terminate(out, Term::Br(a));
                to_a.push((y, out));
            } else {
                m.terminate(out, Term::Br(b));
                to_b.push((y, out));
            }
            at = next;
        }
        m.terminate(at, Term::Br(a));
        to_a.push((x, at));
        let (pa, pb) = (m.phi(a, i32t), m.phi(b, i32t));
        m.set_phi(pa, to_a);
        m.set_phi(pb, to_b);
        let mut va = pa;
        for _ in 0..20 {
            va = m.call(a, call, vec![va]);
        }
        let vb = m.call(b, call, vec![pb]);
        m.terminate(a, Term::Br(end));
        m.terminate(b, Term::Br(end));
        let pe = m.phi(end, i32t);
        m.set_phi(pe, vec![(va, a), (vb, b)]);
        // (a value made above the tree, read below it)
        let last = m.bin(end, Bin::Xor, pe, own);
        m.call(end, call, vec![last]);
        m.terminate(end, Term::Ret);
        m
    }

    #[test]
    fn a_join_reached_from_the_side_is_split_into_nested_ifs() {
        let mut m = ladder(2, false);
        assert!(m.joins_left());
        assert!(m.split_joins_checked());
        assert!(!m.joins_left());
        let _ = m.write();
    }

    /// Two large joins of many ways in: one block they all meet in, not a copy per way.
    #[test]
    fn a_tree_left_for_two_large_joins_meets_in_one_block() {
        let mut m = ladder(60, false);
        let before: usize = m.blocks.iter().map(|b| b.body.len()).sum();
        assert!(m.split_joins_checked());
        assert!(!m.joins_left());
        let after: usize = m.blocks.iter().map(|b| b.body.len()).sum();
        assert!(after <= before + before * BUDGET);
        let _ = m.write();
    }

    /// Lanes that part at the first test may meet in the joins: their wave operations would
    /// see other lanes in a copy.
    #[test]
    fn a_join_lanes_meet_in_is_left_alone() {
        let mut m = ladder(2, true);
        assert!(!m.split_joins_checked());
    }

    /// Every compute container of a folder, split and run before and after:
    /// `JAXE_TEST_CONTAINERS=<folder> JAXE_SPLIT_JOINS=all JAXE_SHADER_OPT=200959 JAXE_RDNA_FLOAT=1
    /// cargo test -p jaxe-shader split_programs_run_as_before -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs saved containers"]
    fn split_programs_run_as_before() {
        let dir = std::env::var("JAXE_TEST_CONTAINERS").expect("JAXE_TEST_CONTAINERS");
        let files: Vec<_> = std::fs::read_dir(dir)
            .expect("the folder")
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.to_string_lossy().ends_with(".compute.cdxil"))
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let bad = std::sync::Mutex::new(Vec::new());
        crate::emit::set_host_rdna(true);
        crate::emit::set_host_max_wave(64);
        crate::emit::set_host_native_16bit(true);
        crate::emit::set_view_heap_limit(999_999);
        crate::emit::set_view_title_limit(606_782);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(f) = files.get(k) else { break };
                        let bytes = std::fs::read(f).expect("the container");
                        let r = std::panic::catch_unwind(|| crate::emit::translate(&bytes).is_ok());
                        if r.is_err() {
                            bad.lock().unwrap().push(f.clone());
                        }
                    }
                });
            }
        });
        let bad = bad.into_inner().unwrap();
        println!("{} containers, {} differ: {bad:?}", files.len(), bad.len());
        assert!(!files.is_empty() && bad.is_empty());
    }

    #[test]
    fn nested_ifs_are_left_alone() {
        let Made {
            mut m, call, i32t, ..
        } = module();
        let (b0, t, f, j) = (m.new_block(), m.new_block(), m.new_block(), m.new_block());
        let code = m.i32(118);
        let x = m.call(b0, call, vec![code]);
        let c = m.cmp(b0, pred::EQ, x, code);
        m.terminate(b0, Term::CondBr(c, t, f));
        m.terminate(t, Term::Br(j));
        m.terminate(f, Term::Br(j));
        let p = m.phi(j, i32t);
        m.set_phi(p, vec![(x, t), (code, f)]);
        m.call(j, call, vec![p]);
        m.terminate(j, Term::Ret);
        assert!(!m.split_joins_checked());
    }
}
