//! The three small bars beside the playing song, as in modules/now-bars.js: each
//! glides through its own fixed loop of heights, fifteen steps a second.

type Moves = &'static [(u32, f32)];
const LOOPS: [Moves; 3] = [
    &[
        (3, 0.82),
        (5, 0.34),
        (4, 0.6),
        (5, 0.26),
        (3, 0.94),
        (6, 0.42),
        (3, 0.7),
        (5, 0.3),
        (4, 0.86),
        (4, 0.5),
        (3, 0.66),
        (6, 0.22),
        (4, 0.76),
        (6, 0.38),
        (3, 0.58),
        (5, 0.28),
    ],
    &[
        (4, 0.7),
        (4, 0.46),
        (3, 1.0),
        (6, 0.36),
        (4, 0.78),
        (5, 0.52),
        (3, 0.88),
        (7, 0.3),
        (4, 0.64),
        (4, 0.44),
        (4, 0.96),
        (6, 0.4),
        (3, 0.72),
        (5, 0.24),
        (4, 0.84),
        (5, 0.48),
    ],
    &[
        (3, 0.56),
        (4, 0.24),
        (3, 0.74),
        (5, 0.4),
        (3, 0.62),
        (4, 0.2),
        (4, 0.88),
        (5, 0.32),
        (3, 0.5),
        (4, 0.28),
        (3, 0.8),
        (6, 0.18),
        (3, 0.6),
        (4, 0.36),
        (4, 0.7),
        (5, 0.26),
        (3, 0.46),
        (4, 0.22),
        (4, 0.66),
        (5, 0.3),
    ],
];

fn at(moves: Moves, step: u32) -> f32 {
    let mut left = step % moves.iter().map(|m| m.0).sum::<u32>();
    let mut from = moves[moves.len() - 1].1;
    for &(steps, to) in moves {
        if left < steps {
            let eased = (1. - (std::f32::consts::PI * (left + 1) as f32 / steps as f32).cos()) / 2.;
            return from + (to - from) * eased;
        }
        left -= steps;
        from = to;
    }
    from
}

pub fn heights(step: u32) -> Vec<f32> {
    LOOPS.iter().map(|m| at(m, step)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_move_ends_on_its_height() {
        assert!((super::heights(2)[0] - 0.82).abs() < 1e-5);
        assert!((super::heights(7)[0] - 0.34).abs() < 1e-5);
    }
}
