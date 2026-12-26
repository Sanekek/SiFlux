use super::*;

const RIGHT: Point = [1., 0.];
const LEFT: Point = [-1., 0.];
const DOWN: Point = [0., 1.];

fn pin(x: f32, y: f32, out: Point) -> Pin {
    Pin { at: [x, y], out }
}

fn part(x: f32, y: f32, w: f32, h: f32) -> Wall {
    Wall { area: Area { min: [x, y], max: [x + w, y + h] }, margin: 10., kind: Kind::Part, pin: None }
}

fn laid(mut router: Router) -> Router {
    while !router.done() {
        router.step();
    }
    router
}

fn lay(pins: &[Pin], nets: &[&[usize]], walls: &[Wall]) -> Router {
    let nets = nets.iter().map(|net| net.to_vec()).collect();
    laid(Router::new(Plan { pins: pins.to_vec(), nets, walls: walls.to_vec() }))
}

fn path(router: &Router, a: usize, b: usize) -> Vec<Point> {
    router.paths(&[[a, b]]).remove(0)
}

fn lines(router: &Router) -> Vec<Vec<Line>> {
    (0..router.plan.nets.len()).map(|net| router.lines(net)).collect()
}

/// Whether a line goes through the inside of an area.
fn inside([a, b]: Line, area: Area) -> bool {
    (0..2).all(|i| a[i].min(b[i]) < area.max[i] && a[i].max(b[i]) > area.min[i])
}

/// Where different nets cross. Panics if they touch in any other way.
fn crossings(router: &Router) -> usize {
    let all = lines(router);
    let mut count = 0;
    for (i, net) in all.iter().enumerate() {
        for &[a, b] in all[..i].iter().flatten() {
            for &[c, d] in net {
                if (0..2).any(|i| a[i].max(b[i]) < c[i].min(d[i]) || a[i].min(b[i]) > c[i].max(d[i])) {
                    continue;
                }
                let across = usize::from(a[0] == b[0]);
                let within = |at: f32, [a, b]: Line, i: usize| at > a[i].min(b[i]) && at < a[i].max(b[i]);
                assert!(
                    c[across] == d[across] && within(c[across], [a, b], across)
                        || within(a[1 - across], [c, d], 1 - across) && within(c[across], [a, b], across),
                    "{a:?} {b:?} touches {c:?} {d:?}"
                );
                count += 1;
            }
        }
    }
    count
}

/// Every pair of pins of a net has a way that leaves both of them straight.
fn connected(router: &Router) {
    let plan = &router.plan;
    for net in plan.nets.iter().filter(|net| net.len() > 1) {
        for pair in net.windows(2) {
            let way = path(router, pair[0], pair[1]);
            assert!(way.windows(2).all(|s| (s[0][0] == s[1][0]) != (s[0][1] == s[1][1])), "{way:?}");
            for (pin, at, next) in [(pair[0], way[0], way[1]), (pair[1], way[way.len() - 1], way[way.len() - 2])] {
                let Pin { at: start, out } = plan.pins[pin];
                assert_eq!(at, start);
                let along = (0..2).map(|i| (next[i] - at[i]) * out[i]).sum::<f32>();
                assert!(out == [0., 0.] || along >= PITCH - 0.01 || way.len() == 2, "{way:?}");
            }
        }
    }
}

/// A repeatable sequence of numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

/// Parts with a pin on both sides, wherever there is room, and nets of two to five pins.
fn random(seed: u64) -> Plan {
    let mut random = Random(seed);
    let mut plan = Plan::default();
    let mut cells: Vec<_> = (0..36).collect();
    for _ in 0..12 {
        let cell = cells.remove(random.below(cells.len()));
        let (x, y) = ((cell % 6 * 160 + random.below(40)) as f32, (cell / 6 * 120 + random.below(40)) as f32);
        plan.walls.push(part(x, y, 60., 30.));
        plan.pins.extend([pin(x, y + 15., LEFT), pin(x + 60., y + 15., RIGHT)]);
    }
    let mut free: Vec<_> = (0..plan.pins.len()).collect();
    while free.len() > 5 {
        let size = 2 + random.below(4);
        plan.nets.push((0..size).map(|_| free.remove(random.below(free.len()))).collect());
    }
    plan
}

/// Parts and junctions wherever they land, also on top of each other.
fn crowd(seed: u64) -> Plan {
    let mut random = Random(seed);
    let mut plan = Plan::default();
    for _ in 0..6 + random.below(10) {
        let [x, y] = [0; 2].map(|_: i32| 20. * random.below(14) as f32);
        let pin = |x, y, out| Pin { at: [x, y], out };
        plan.walls.push(match random.below(4) {
            0 => {
                plan.pins.push(pin(x, y, [0., 0.]));
                Wall { pin: Some(plan.pins.len() - 1), ..part(x - 4., y - 4., 8., 8.) }
            }
            1 => {
                plan.pins.extend([pin(x, y, [0., -1.]), pin(x, y + 80., DOWN)]);
                part(x - 10., y + 4., 20., 72.)
            }
            2 => {
                plan.pins.extend([pin(x, y, LEFT), pin(x + 80., y, RIGHT), pin(x + 40., y + 20., DOWN)]);
                part(x + 4., y - 10., 72., 26.)
            }
            _ => {
                plan.pins.extend([pin(x, y, LEFT), pin(x + 80., y, RIGHT)]);
                part(x + 4., y - 10., 72., 20.)
            }
        });
    }
    let mut free: Vec<_> = (0..plan.pins.len()).collect();
    while free.len() > 6 {
        let size = 2 + random.below(5);
        plan.nets.push((0..size).map(|_| free.remove(random.below(free.len()))).collect());
    }
    plan
}

#[test]
fn parts_on_top_of_each_other_still_get_all_their_wires() {
    for seed in 0..120 {
        let router = laid(Router::new(crowd(seed)));
        for net in &router.plan.nets {
            for pair in net.windows(2) {
                let way = path(&router, pair[0], pair[1]);
                let ends = [pair[0], pair[1]].map(|pin| router.plan.pins[pin].at);
                assert_eq!((way.first(), way.last()), (Some(&ends[0]), Some(&ends[1])), "{seed}");
                assert!(way.windows(2).all(|s| s[0][0] == s[1][0] || s[0][1] == s[1][1]), "{seed}: {way:?}");
            }
        }
    }
}

#[test]
fn a_free_way_is_straight() {
    let router = lay(&[pin(0., 0., RIGHT), pin(200., 0., LEFT)], &[&[0, 1]], &[]);
    assert_eq!(path(&router, 0, 1), [[0., 0.], [200., 0.]]);
    assert_eq!(path(&router, 1, 0), [[200., 0.], [0., 0.]]);
    // Pins closer than two leads too.
    let router = lay(&[pin(0., 0., RIGHT), pin(10., 0., LEFT)], &[&[0, 1]], &[]);
    assert_eq!(path(&router, 0, 1), [[0., 0.], [10., 0.]]);
}

#[test]
fn wires_go_around_parts_with_some_room() {
    let wall = part(80., -40., 40., 100.);
    let router = lay(&[pin(0., 0., RIGHT), pin(200., 0., LEFT)], &[&[0, 1]], &[wall]);
    let way = path(&router, 0, 1);
    assert_eq!((way.len(), way[2][1]), (6, -50.), "{way:?} is the shorter way around");
    assert!(way.windows(2).all(|s| !inside([s[0], s[1]], wall.area.grown(9.9))));
    // The net of a junction may pass it.
    let router = lay(&[pin(0., 0., RIGHT), pin(200., 0., LEFT)], &[&[0, 1]], &[Wall { pin: Some(0), ..wall }]);
    assert_eq!(path(&router, 0, 1).len(), 2);
}

#[test]
fn a_net_shares_its_way_and_splits_where_it_is_best() {
    let pins = [pin(0., 0., RIGHT), pin(300., -60., LEFT), pin(300., 0., LEFT), pin(300., 60., LEFT)];
    let router = lay(&pins, &[&[0, 1, 2, 3]], &[]);
    connected(&router);
    let length: f32 = router.lines(0).iter().map(|[a, b]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs()).sum();
    // One line across, one down and three short ones, as near to the pins as wires turn.
    assert_eq!(length, 300. + 120. + 2. * PITCH);
    assert_eq!(router.dots(0), [[288., 0.]]);
}

#[test]
fn nets_that_can_do_without_a_crossing_have_none() {
    // The first net alone would take the way that cuts the other one off.
    let pins = [pin(0., 0., RIGHT), pin(0., 30., RIGHT), pin(200., 60., LEFT), pin(200., 90., LEFT)];
    let router = lay(&pins, &[&[0, 2], &[1, 3]], &[]);
    connected(&router);
    assert_eq!(crossings(&router), 0);
    // These have to cross once.
    let router = lay(&pins, &[&[0, 3], &[1, 2]], &[]);
    connected(&router);
    assert_eq!(crossings(&router), 1);
}

#[test]
fn wires_beside_each_other_share_the_room() {
    let pins = [pin(0., 0., RIGHT), pin(0., 30., RIGHT), pin(300., 100., LEFT), pin(300., 130., LEFT)];
    let router = lay(&pins, &[&[0, 2], &[1, 3]], &[]);
    let turns = [path(&router, 0, 2)[1][0], path(&router, 1, 3)[1][0]];
    assert!((turns[0] - turns[1]).abs() > 3. * PITCH, "{turns:?}");
}

#[test]
fn a_line_has_no_needless_steps() {
    // The row of a keypad: only the first part pushes the line away from the pins.
    let pins: Vec<_> = (0..3).map(|i| pin(i as f32 * 100., 0., DOWN)).collect();
    let router = lay(&pins, &[&[0, 1, 2]], &[part(40., 14., 20., 8.)]);
    connected(&router);
    let levels: BTreeSet<_> =
        router.lines(0).iter().filter(|[a, b]| a[1] == b[1]).map(|[a, _]| a[1].to_bits()).collect();
    assert_eq!(levels.len(), 1, "{:?}", router.lines(0));
}

#[test]
fn any_plan_gets_proper_wires() {
    let mut dots = 0;
    for seed in 0..40 {
        let plan = random(seed);
        let router = laid(Router::new(plan.clone()));
        connected(&router);
        crossings(&router);
        for (net, lines) in lines(&router).into_iter().enumerate() {
            for line in lines {
                assert!(plan.walls.iter().all(|wall| !inside(line, wall.area)), "{seed}: {line:?} covers a part");
            }
            for dot in router.dots(net) {
                dots += 1;
                let near = |pin: &usize| {
                    let at = plan.pins[*pin].at;
                    (at[0] - dot[0]).abs() + (at[1] - dot[1]).abs() < PITCH - 0.01
                };
                assert!(!plan.nets[net].iter().any(near), "{seed}: a dot on the lead of a pin at {dot:?}");
            }
        }
        assert_eq!(lines(&router), lines(&laid(Router::new(plan))), "the same every time");
    }
    assert!(dots > 40);
}

#[test]
fn a_change_leaves_the_other_nets_alone() {
    let mut moved = 0;
    for seed in 0..20 {
        let mut plan = random(seed);
        let old = lines(&laid(Router::new(plan.clone())));
        // One part goes a bit to the side.
        let ends = [0, 1];
        ends.iter().for_each(|&pin: &usize| plan.pins[pin].at[0] += 10.);
        let area = &mut plan.walls[0].area;
        (area.min[0], area.max[0]) = (area.min[0] + 10., area.max[0] + 10.);
        let kept: Vec<_> = plan
            .nets
            .iter()
            .zip(&old)
            .map(|(net, lines)| {
                let hit = lines.iter().any(|line| inside(*line, plan.walls[0].area.grown(10.)));
                if hit || net.iter().any(|pin| ends.contains(pin)) { vec![] } else { lines.clone() }
            })
            .collect();
        let draft = laid(Router::resume(plan.clone(), kept.clone(), true));
        let after = laid(Router::resume(plan, kept.clone(), false));
        for router in [&draft, &after] {
            connected(router);
            crossings(router);
        }
        for (net, lines) in kept.iter().enumerate().filter(|(_, lines)| !lines.is_empty()) {
            let sorted = |lines: &[Line]| {
                let mut all: Vec<_> = lines.iter().map(|line| line.map(|at| at.map(f32::to_bits))).collect();
                all.sort_unstable();
                all
            };
            assert_eq!(sorted(&draft.lines(net)), sorted(lines), "{seed}: a draft moves nothing else");
            moved += usize::from(sorted(&after.lines(net)) != sorted(lines));
        }
    }
    assert!(moved <= 6, "{moved} nets moved for no good reason");
}

#[test]
fn nothing_to_lay_is_no_problem() {
    let router = lay(&[], &[], &[]);
    assert!(router.complete() && router.paths(&[]).is_empty());
    let router = lay(&[pin(0., 0., RIGHT)], &[&[0]], &[part(5., -5., 10., 10.)]);
    assert!(router.lines(0).is_empty());
}

#[test]
fn a_pin_without_a_free_way_still_gets_a_wire() {
    // All around it is a part.
    let router = lay(&[pin(50., 50., RIGHT), pin(300., 50., LEFT)], &[&[0, 1]], &[part(0., 0., 100., 100.)]);
    connected(&router);
}
