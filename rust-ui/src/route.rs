//! Try orthogonal tracks in stable order. A crowded drawing may still have
//! crossings. Connectivity always comes from explicit endpoint pairs.
use eframe::egui::{Pos2, Rect, Vec2, pos2};

fn cost(points: &[Pos2], obstacles: &[Rect]) -> f32 {
    let mut score = 0.;
    for edge in points.windows(2) {
        let length = edge[0].distance(edge[1]);
        if length < 0.01 {
            continue;
        }
        score += length + 10.;
        let run = Rect::from_two_pos(edge[0], edge[1]);
        for r in obstacles {
            if r.intersects(run) {
                score += 20000.;
            }
        }
    }
    score
}
pub fn path(
    (p, dp): (Pos2, Vec2),
    (q, dq): (Pos2, Vec2),
    obstacles: &[Rect],
    index: usize,
) -> Vec<Pos2> {
    let space = 10. + (index % 4) as f32 * 3.;
    let a = p - dp.normalized() * space;
    let b = q - dq.normalized() * space;
    let mut best = vec![a, pos2(a.x, b.y), b];
    let mut score = cost(&best, obstacles);
    let mut consider = |candidate: &[Pos2]| {
        let value = cost(candidate, obstacles);
        if value < score {
            best.clear();
            best.extend(candidate);
            score = value;
        }
    };
    consider(&[a, pos2(b.x, a.y), b]);
    let region = Rect::from_two_pos(a, b);
    let mut outer = region;
    for r in obstacles {
        if region.intersects(*r) {
            outer = outer.union(*r);
        }
    }
    for y in [
        region.center().y,
        outer.top() - space,
        outer.bottom() + space,
    ] {
        consider(&[a, pos2(a.x, y), pos2(b.x, y), b]);
    }
    for x in [
        region.center().x,
        outer.left() - space,
        outer.right() + space,
    ] {
        consider(&[a, pos2(x, a.y), pos2(x, b.y), b]);
    }
    best.insert(0, p);
    best.push(q);
    best
}

#[test]
fn goes_around_a_blocking_part() {
    let block = Rect::from_min_max(pos2(30., -10.), pos2(65., 10.));
    let path = path(
        (Pos2::ZERO, -Vec2::X),
        (pos2(100., 0.), Vec2::X),
        &[block],
        0,
    );
    assert!(cost(&path, &[block]) < 500.);
    assert!(
        path.windows(2)
            .all(|w| w[0].x == w[1].x || w[0].y == w[1].y)
    );
}
