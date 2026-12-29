//! Turns the levels of the ring's two Hall latches into clicks.
//!
//! The ring carries 24 magnets of alternating polarity, 15° apart, over two
//! latches 24° apart, each 3° from a magnet when the ring rests on a click. A
//! latch holds the polarity of the last magnet that passed it, so from one click
//! to the next each latch switches exactly once, and at rest both read the same.
//! Which one switches first gives the direction:
//!
//! ```text
//!              rest      half way     rest
//! clockwise    L=0 R=0   L=0 R=1      L=1 R=1
//! anticlock.   L=0 R=0   L=1 R=0      L=1 R=1
//! ```
//!
//! No debouncing is needed: a latch can't switch back until a magnet of the
//! other polarity reaches it.
#![cfg_attr(not(test), no_std)]

/// Which way the ring turned by one click, seen from the front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Clockwise,
    Anticlockwise,
}

/// The two latch outputs. Only whether they match and which one changed
/// matters, so it's all the same if both are inverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    /// The latch on the left of the top of the ring, seen from the front.
    pub left: bool,
    /// The latch on the right.
    pub right: bool,
}

impl Levels {
    /// Both latches agree only when the ring is on (or nearest) a click.
    fn at_rest(self) -> bool {
        self.left == self.right
    }
}

/// Follows the latches from one click to the next.
#[derive(Debug)]
pub struct Decoder {
    last: Levels,
    /// The way the ring set off from the last click, while it's between two.
    leaving: Option<Turn>,
}

impl Decoder {
    /// Starts from the levels at power-up, without reporting a click.
    pub fn new(levels: Levels) -> Self {
        Self {
            last: levels,
            leaving: None,
        }
    }

    /// Takes the current levels and returns the click that completed, if any.
    ///
    /// Call it often enough to see each latch switch separately. If both have
    /// switched since the last call the direction is unknown, so that click is
    /// dropped rather than guessed.
    pub fn update(&mut self, levels: Levels) -> Option<Turn> {
        let last = core::mem::replace(&mut self.last, levels);
        let left_changed = levels.left != last.left;
        let right_changed = levels.right != last.right;
        let changed = match (left_changed, right_changed) {
            (false, false) => return None,
            (true, true) => {
                self.leaving = None;
                return None;
            }
            (true, false) => Latch::Left,
            (false, true) => Latch::Right,
        };

        if !levels.at_rest() {
            self.leaving = Some(match changed {
                Latch::Left => Turn::Anticlockwise,
                Latch::Right => Turn::Clockwise,
            });
            return None;
        }

        // On a click again. It's a new one only if the other latch finished the
        // move: the same latch switching back means the ring went back.
        let finished = match changed {
            Latch::Left => Turn::Clockwise,
            Latch::Right => Turn::Anticlockwise,
        };
        self.leaving.take().filter(|&turn| turn == finished)
    }
}

enum Latch {
    Left,
    Right,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Degrees between magnets, and so between clicks.
    const PITCH: f64 = 15.0;
    /// Each latch's distance from the top of the ring.
    const OFFSET: f64 = 12.0;

    /// A latch that switches once a magnet of the other polarity is within
    /// `reach` degrees.
    struct Latch {
        angle: f64,
        reach: f64,
        level: bool,
    }

    impl Latch {
        fn sense(&mut self, ring: f64) -> bool {
            // Angles go anticlockwise, seen from the front.
            let magnet = ((self.angle - ring) / PITCH).round();
            if (self.angle - ring - magnet * PITCH).abs() <= self.reach {
                self.level = (magnet as i64).rem_euclid(2) == 0;
            }
            self.level
        }
    }

    /// The ring, its latches and the decoder, starting on a click.
    struct Ring {
        angle: f64,
        left: Latch,
        right: Latch,
        decoder: Decoder,
        clicks: Vec<Turn>,
    }

    impl Ring {
        fn new(reach_left: f64, reach_right: f64) -> Self {
            let latch = |angle, reach| Latch {
                angle,
                reach,
                level: false,
            };
            let mut left = latch(OFFSET, reach_left);
            let mut right = latch(-OFFSET, reach_right);
            let levels = Levels {
                left: left.sense(0.0),
                right: right.sense(0.0),
            };
            Self {
                angle: 0.0,
                left,
                right,
                decoder: Decoder::new(levels),
                clicks: Vec::new(),
            }
        }

        /// Turns to `angle` in small steps, polling as the firmware does.
        fn turn_to(&mut self, angle: f64) {
            let start = self.angle;
            let steps = ((angle - start).abs() / 0.1).ceil() as u32;
            for i in 1..=steps {
                self.angle = start + (angle - start) * f64::from(i) / f64::from(steps);
                let levels = Levels {
                    left: self.left.sense(self.angle),
                    right: self.right.sense(self.angle),
                };
                self.clicks.extend(self.decoder.update(levels));
            }
        }
    }

    /// How near a magnet has to be for a latch to switch: from just past the
    /// rest position (a US1881 at its limit, calculated) to a very sensitive one.
    const REACHES: [f64; 3] = [3.5, 4.4, 5.5];

    #[test]
    fn a_full_turn_is_24_clicks_each_way() {
        for left in REACHES {
            for right in REACHES {
                let mut ring = Ring::new(left, right);
                ring.turn_to(-360.0);
                assert_eq!(ring.clicks, [Turn::Clockwise; 24], "{left} {right}");
                ring.clicks.clear();
                ring.turn_to(0.0);
                assert_eq!(ring.clicks, [Turn::Anticlockwise; 24], "{left} {right}");
            }
        }
    }

    #[test]
    fn each_click_is_reported_by_the_time_the_ring_rests_on_it() {
        for reach in REACHES {
            let mut ring = Ring::new(reach, reach);
            for i in 1..=5 {
                ring.turn_to(-PITCH * f64::from(i));
                assert_eq!(ring.clicks.len(), i as usize, "{reach}");
            }
        }
    }

    #[test]
    fn wobble_on_a_click_does_nothing() {
        let mut ring = Ring::new(4.4, 4.4);
        for _ in 0..10 {
            ring.turn_to(4.0);
            ring.turn_to(-4.0);
        }
        assert_eq!(ring.clicks, []);
    }

    #[test]
    fn turning_part_way_and_back_does_nothing() {
        for reach in REACHES {
            let mut ring = Ring::new(reach, reach);
            ring.turn_to(-10.0);
            ring.turn_to(0.0);
            ring.turn_to(10.0);
            ring.turn_to(0.0);
            assert_eq!(ring.clicks, [], "{reach}");
        }
    }

    #[test]
    fn direction_can_change_after_any_click() {
        let mut ring = Ring::new(4.4, 4.4);
        ring.turn_to(-2.0 * PITCH);
        ring.turn_to(-PITCH);
        ring.turn_to(-2.0 * PITCH);
        assert_eq!(
            ring.clicks,
            [
                Turn::Clockwise,
                Turn::Clockwise,
                Turn::Anticlockwise,
                Turn::Clockwise
            ]
        );
    }

    #[test]
    fn a_missed_half_step_is_dropped_and_the_next_click_still_counts() {
        let at = |left, right| Levels { left, right };
        let mut decoder = Decoder::new(at(false, false));
        assert_eq!(decoder.update(at(true, true)), None);
        assert_eq!(decoder.update(at(true, false)), None);
        assert_eq!(decoder.update(at(false, false)), Some(Turn::Clockwise));
    }

    #[test]
    fn powering_up_between_clicks_reports_nothing_until_a_whole_one() {
        let at = |left, right| Levels { left, right };
        let mut decoder = Decoder::new(at(false, true));
        assert_eq!(decoder.update(at(true, true)), None);
        assert_eq!(decoder.update(at(true, false)), None);
        assert_eq!(decoder.update(at(false, false)), Some(Turn::Clockwise));
    }
}
