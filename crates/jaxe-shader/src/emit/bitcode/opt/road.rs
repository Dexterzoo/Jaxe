//! Derive both candidate UV pairs before the material branches diverge.
//! The four normal reads still execute only for the selected layers.
//! Based on the road artifact reported by rison1337 (Vodka #1566).
use super::*;

struct Layer {
    block: usize,
    read: u32,
    choose: V,
    coords: [V; 4],
}

impl Module {
    pub(super) fn explicit_road_normals(&mut self) -> bool {
        let Some(&sample) = self.func_ids.get("dx.op.sample.f32") else {
            return false;
        };
        let live = self.reached();
        // The RX 6000 optimizer can leave a bitcast after each integer
        // select, while the other profiles select floating coordinates.
        let selection = |coord| match self.op_of(coord) {
            Some(&Op::Cast(Cast::Bitcast, bits)) => self.op_of(bits),
            op => op,
        };
        let mut reads = Vec::new();
        let mut used = HashMap::<u32, u32>::new();
        for (block, b) in self.blocks.iter().enumerate().filter(|(i, _)| live[*i]) {
            for &id in &b.body {
                match &self.insts[id as usize].op {
                    Op::Extract(V::Inst(source), channel) if *channel < 32 => {
                        *used.entry(*source).or_default() |= 1 << channel;
                    }
                    Op::Call(f, args) if *f == sample && args.len() == 11 => {
                        if let (Some(&Op::Select(a, x, u)), Some(&Op::Select(b, y, v))) =
                            (selection(args[3]), selection(args[4]))
                            && a == b
                        {
                            reads.push(Layer {
                                block,
                                read: id,
                                choose: a,
                                coords: [x, y, u, v],
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        reads.retain(|layer| used.get(&layer.read) == Some(&3));
        if reads.len() != 4 {
            return false;
        }
        let coords = reads[0].coords;
        let Some(join) = self.blocks.iter().position(|b| {
            coords
                .iter()
                .all(|v| matches!(v, V::Inst(i) if b.phis.contains(i)))
        }) else {
            return false;
        };
        let tree = self.dominator_tree();
        if !live[join]
            || reads.iter().any(|r| {
                r.coords != coords || r.block == join || !Self::dominates(&tree.idom, join, r.block)
            })
        {
            return false;
        }

        let float = self.float();
        let pad = self.undef(float);
        let coords = coords.map(|v| {
            if self.type_of(v) == float {
                v
            } else {
                self.cast(join, Cast::Bitcast, v, float)
            }
        });
        let mut axes = [[pad; 4]; 2];
        for (axis, values) in axes.iter_mut().enumerate() {
            for (dst, coord) in values.iter_mut().zip(coords) {
                *dst = self.emit_dx_op(
                    join,
                    "unary.f32",
                    Attr::ReadNone,
                    float,
                    85 + axis as u32,
                    &[coord],
                );
            }
        }
        for layer in reads {
            let b = layer.block;
            let index = layer.read as usize;
            let Op::Call(_, mut args) = self.insts[index].op.clone() else {
                unreachable!()
            };
            // Keep the original result ID so all its consumers stay intact.
            let clamp = args.pop().unwrap();
            let start = self.blocks[b].body.len();
            for [x, y, u, v] in axes {
                args.push(self.select(b, layer.choose, x, u));
                args.push(self.select(b, layer.choose, y, v));
                args.push(pad);
            }
            args.push(clamp);
            let ret = self.insts[index].ty;
            let V::Inst(new) =
                self.emit_dx_op(b, "sampleGrad.f32", Attr::ReadOnly, ret, 63, &args[1..])
            else {
                unreachable!()
            };
            let mut inserted = self.blocks[b].body.split_off(start);
            inserted.pop();
            self.insts.swap(index, new as usize);
            let body = &mut self.blocks[b].body;
            let before = body.iter().position(|i| *i == layer.read).unwrap();
            body.splice(before..before, inserted);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Term;
    use super::*;
    #[test]
    fn only_a_complete_set_of_four_road_normals_changes() {
        for layers in [3, 4, 5] {
            let mut m = Module::default();
            let f = m.float();
            let result = m.named_struct("dx.types.ResRet.f32", vec![f; 4]);
            let main = m.new_block();
            let join = m.new_block();
            let arm = m.new_block();
            let end = m.new_block();
            m.terminate(main, Term::Br(join));
            let x = m.f32(0);
            let coords = [0; 4].map(|_| {
                let v = m.phi(join, f);
                m.set_phi(v, vec![(x, main)]);
                v
            });
            let yes = m.i32(1);
            m.terminate(join, Term::CondBr(yes, arm, end));
            let u = m.select(arm, yes, coords[0], coords[2]);
            let v = m.select(arm, yes, coords[1], coords[3]);
            for _ in 0..layers {
                let mut args = [x; 10];
                args[2] = u;
                args[3] = v;
                let sample = m.emit_dx_op(arm, "sample.f32", Attr::ReadOnly, result, 60, &args);
                m.extract(arm, sample, 0);
                m.extract(arm, sample, 1);
            }
            m.terminate(arm, Term::Br(end));
            m.terminate(end, Term::Ret);
            assert_eq!(m.explicit_road_normals(), layers == 4);
            assert_eq!(m.blocks[join].body.len(), if layers == 4 { 8 } else { 0 });
            let count = m.blocks[arm].body.iter().filter(|&&id| {
                matches!(&m.insts[id as usize].op, Op::Call(i, a)
                    if m.funcs[*i as usize].name == "dx.op.sampleGrad.f32" && a.len() == 17 && a[16] == x)
            }).count();
            assert_eq!(count, if layers == 4 { 4 } else { 0 });
        }
    }
}
