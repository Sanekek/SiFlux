//! How readable the wires of a diagram are.
use super::{PITCH, Routes};
use crate::canvas::geometry::{Diagram, Part};
use eframe::egui::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Debug, Clone, Copy)]
pub struct Score {
    /// Places where different nets cross.
    pub crossings: usize,
    /// Places where different nets touch, overlap or turn on each other, so they look connected.
    pub touches: usize,
    /// Wires on a part or its caption.
    pub covered: usize,
    pub bends: usize,
    pub dots: usize,
    pub length: f32,
    /// Length beside another net with less than a lane between.
    pub tight: f32,
    /// Wires that are longer than half more than they need to be.
    pub detours: usize,
    /// Pairs of parts that are on each other or on a caption. That is up to whoever places them, so it is not in
    /// the total.
    pub stacked: usize,
}

impl Score {
    /// In pixels of wire: what the reader pays.
    pub fn total(&self) -> f32 {
        self.length
            + 90. * self.crossings as f32
            + 25. * self.bends as f32
            + 1000. * (self.touches + self.covered) as f32
            + self.tight
            + 100. * self.detours as f32
    }
}

/// The lines of each net without repeats: axis, lane and the stretches on it.
fn lines(d: &Diagram, routes: &Routes) -> Vec<Vec<(usize, f32, f32, f32)>> {
    let mut nets = BTreeMap::<usize, BTreeMap<(usize, u32), Vec<(f32, f32)>>>::new();
    for (pair, path) in d.wires.iter().zip(&routes.paths) {
        let net = nets.entry(d.pin_net[&pair[0]]).or_default();
        for s in path.windows(2) {
            let axis = usize::from(s[0].x == s[1].x);
            assert_eq!(s[0][1 - axis], s[1][1 - axis], "{pair:?} is straight");
            let run = (s[0][axis].min(s[1][axis]), s[0][axis].max(s[1][axis]));
            net.entry((axis, (s[0][1 - axis] + 0.).to_bits())).or_default().push(run);
        }
    }
    nets.into_values()
        .map(|net| {
            let mut all = vec![];
            for ((axis, lane), mut runs) in net {
                runs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut last: Option<(f32, f32)> = None;
                for run in runs {
                    match &mut last {
                        Some(last) if run.0 <= last.1 => last.1 = last.1.max(run.1),
                        _ => {
                            all.extend(last.map(|(a, b)| (axis, f32::from_bits(lane), a, b)));
                            last = Some(run);
                        }
                    }
                }
                all.extend(last.map(|(a, b)| (axis, f32::from_bits(lane), a, b)));
            }
            all
        })
        .collect()
}

pub fn score(d: &Diagram, routes: &Routes) -> Score {
    let mut s = Score::default();
    let nets = lines(d, routes);
    for (i, net) in nets.iter().enumerate() {
        s.length += net.iter().map(|(_, _, a, b)| b - a).sum::<f32>();
        for other in &nets[..i] {
            for &(axis, lane, from, to) in net {
                for &(axis2, lane2, from2, to2) in other {
                    if axis != axis2 {
                        // How far the crossing is from the nearest end.
                        let room = (lane2 - from).min(to - lane2).min(lane - from2).min(to2 - lane);
                        if room > -3. {
                            *(if room < 3. { &mut s.touches } else { &mut s.crossings }) += 1;
                        }
                    } else {
                        let along = to.min(to2) - from.max(from2);
                        let gap = (lane - lane2).abs();
                        if along > -3. && gap < 3. {
                            s.touches += 1;
                        } else if along > 0. && gap < PITCH - 1. {
                            s.tight += along;
                        }
                    }
                }
            }
        }
    }
    let mut bends = BTreeSet::new();
    for (pair, path) in d.wires.iter().zip(&routes.paths) {
        bends.extend(
            path.iter().skip(1).rev().skip(1).map(|at| (d.pin_net[&pair[0]], at.x.to_bits(), at.y.to_bits())),
        );
        let length: f32 = path.windows(2).map(|s| s[0].distance(s[1])).sum();
        let gap = (d.pins[&pair[0]].0 - d.pins[&pair[1]].0).abs();
        s.detours += usize::from(length > 1.5 * (gap.x + gap.y) + 80.);
        for part in d.parts.values().filter(|part| part.pins.len() > 1) {
            let own = part.pins.iter().any(|(pin, _)| pair.contains(pin));
            for s2 in path.windows(2) {
                let run = Rect::from_two_pos(s2[0], s2[1]);
                // A wire leaves its own part from the edge of it.
                let body = part.bounds.shrink(if own { 3. } else { 0. });
                s.covered +=
                    usize::from(run.intersects(body) || part.label.is_positive() && run.intersects(part.label));
            }
        }
    }
    let parts: Vec<_> = d.parts.values().collect();
    let on = |a: &Part, b: &Part| {
        let of = |part: &Part| [part.bounds, part.label].map(|r| r.shrink(1.));
        of(a).iter().any(|r| of(b).iter().any(|other| r.is_positive() && r.intersects(*other)))
    };
    s.stacked = (0..parts.len()).map(|i| parts[..i].iter().filter(|part| on(parts[i], part)).count()).sum();
    s.bends = bends.len();
    s.dots = routes.branches.len();
    s
}
