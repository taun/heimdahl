// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A move's speed: up from the start speed, along at the top speed, and back down.
//!
//! It works in the square of the speed, which changes by twice the acceleration every step. So a
//! word of steps costs one square root, and the ramp down needs no planning ahead: a word is
//! never faster than the steps left after it can slow down from.

use crate::step::StepWord;

/// The most acceleration, in steps a second squared: the fastest speed from nothing in 50 ms.
pub const MAX_ACCEL: u32 = 1_000_000;

/// How much the square of the speed changes in a step.
fn gain(accel: u32) -> u64 {
    2 * u64::from(accel.clamp(1, MAX_ACCEL))
}

/// What's left of one move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ramp {
    start: u64,
    top: u64,
    /// How much the square of the speed changes in a step.
    gain: u64,
    /// The square of the last word's speed, or 0 before the first.
    square: u64,
    /// The last word's steps.
    count: u32,
    left: u32,
}

impl Ramp {
    /// A move of `steps`. It starts at `start`, or at `top` if that's slower.
    pub fn new(start: u32, top: u32, accel: u32, steps: u32) -> Self {
        let square = |sps: u32| u64::from(sps) * u64::from(sps);
        Self {
            start: square(start.min(top)),
            top: square(top),
            gain: gain(accel),
            square: 0,
            count: 0,
            left: steps,
        }
    }

    /// The steps it hasn't given out.
    pub fn left(&self) -> u32 {
        self.left
    }

    /// Ends the move as soon as `accel` allows, whatever it was moving with.
    pub fn stop(&mut self, accel: u32) {
        self.gain = gain(accel);
        let over = self.square.saturating_sub(self.start);
        let steps = over.div_ceil(self.gain);
        self.left = self.left.min(u32::try_from(steps).unwrap_or(u32::MAX));
    }

    /// The next word of steps, or `None` at the end.
    pub fn next_word(&mut self) -> Option<StepWord> {
        if self.left == 0 {
            return None;
        }
        let climbed = |count: u32| {
            let climbed = self.square + self.gain * u64::from(count);
            climbed.clamp(self.start, self.top)
        };
        // The fastest it can go for `count` steps and still slow down in the ones after.
        let slowed = |count: u32| self.start + self.gain * u64::from(self.left - count);
        let fits = |square: u64| StepWord::steps_at(root(square)).min(self.left);
        // How many steps fit depends on the speed, and the speed on how many there are. The most
        // that fit keep the FIFO from running dry before the next feed.
        let fastest = climbed(self.count);
        let mut count = fits(fastest);
        while count > 1 && count > fits(fastest.min(slowed(count))) {
            count -= 1;
        }
        let square = climbed(self.count.min(count)).min(slowed(count));
        let word = StepWord::new(root(square), count)?;
        self.square = square;
        self.count = count;
        self.left -= count;
        Some(word)
    }
}

/// The square root. A speed's square fits in 32 bits.
fn root(square: u64) -> u32 {
    u32::try_from(square).unwrap_or(u32::MAX).isqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step::{CLOCK_HZ, MAX_SPS, MIN_SPS};
    use proptest::prelude::*;

    /// Each word's speed, in steps a second, and how long it lasts, in seconds.
    fn speeds(words: &[StepWord]) -> Vec<(f64, f64)> {
        let clock = f64::from(CLOCK_HZ);
        words
            .iter()
            .map(|w| (clock / f64::from(w.period()), f64::from(w.cycles()) / clock))
            .collect()
    }

    /// Checks the speed never changes quicker than `accel`, between the middles of two words.
    fn check(words: &[StepWord], start: u32, top: u32, accel: u32) {
        let speeds = speeds(words);
        // An interval is a whole number of cycles, and an even one, so a speed is that far off.
        let grain = |sps: f64| 1.0 + sps * sps * 2.0 / f64::from(CLOCK_HZ);
        for (sps, _) in &speeds {
            assert!(*sps <= f64::from(top) + grain(*sps), "{sps} over {top}");
        }
        for pair in speeds.windows(2) {
            let [(a, a_time), (b, b_time)] = pair else {
                unreachable!()
            };
            let most = f64::from(accel) * (a_time + b_time) / 2.0;
            let change = (b - a).abs();
            assert!(
                change <= most * 1.001 + grain(a.max(*b)),
                "{a} to {b} is {change}, over {most}"
            );
        }
        let slowest = f64::from(start.min(top));
        for end in [speeds.first(), speeds.last()].into_iter().flatten() {
            let one = (2.0 * f64::from(accel) * 256.0 + slowest * slowest).sqrt();
            assert!(end.0 <= one + grain(end.0), "an end at {}", end.0);
        }
    }

    /// Checks that no word but the last is so short that 8 of them can't outlast a feed.
    fn check_lengths(words: &[StepWord]) {
        let (_, rest) = words.split_last().unwrap();
        for word in rest {
            assert!(word.cycles() >= CLOCK_HZ / 5_000, "{word:?} in {rest:?}");
        }
    }

    fn drain(ramp: &mut Ramp) -> Vec<StepWord> {
        core::iter::from_fn(|| ramp.next_word()).collect()
    }

    #[test]
    fn reaches_the_top_speed_and_comes_back() {
        let words = drain(&mut Ramp::new(500, 40_000, 200_000, 50_000));
        let speeds = speeds(&words);
        assert!((speeds[0].0 - 500.0).abs() < 1.0);
        assert!((speeds[speeds.len() / 2].0 - 40_000.0).abs() < 20.0);
        assert!((speeds[speeds.len() - 1].0 - 500.0).abs() < 1.0);
        // 0.2 s up, 0.2 s down, and the steps between at the top speed.
        let time: f64 = speeds.iter().map(|(_, time)| time).sum();
        let ideal = 2.0 * 39_500.0 / 200_000.0 + (50_000.0 - 7_998.75) / 40_000.0;
        assert!((time / ideal - 1.0).abs() < 0.02, "{time} s, not {ideal}");
    }

    #[test]
    fn a_stop_takes_no_longer_than_it_must() {
        let mut ramp = Ramp::new(500, 40_000, 200_000, 1_000_000);
        while ramp
            .next_word()
            .is_some_and(|w| w.period() > CLOCK_HZ / 39_000)
        {}
        ramp.stop(200_000);
        assert!(ramp.left() <= 4_000, "{} steps to stop", ramp.left());
        // However gently it was moving.
        let mut gentle = Ramp::new(500, 40_000, 500, 10_000_000);
        while gentle
            .next_word()
            .is_some_and(|w| w.period() > CLOCK_HZ / 39_000)
        {}
        gentle.stop(200_000);
        assert!(gentle.left() <= 4_000, "{} steps to stop", gentle.left());
        let mut unstarted = Ramp::new(500, 40_000, 200_000, 100);
        unstarted.stop(200_000);
        assert_eq!(unstarted.next_word(), None);
    }

    proptest! {
        #[test]
        fn keeps_to_its_limits(
            start in MIN_SPS..=5_000,
            top in MIN_SPS..=MAX_SPS,
            accel in 100u32..=MAX_ACCEL,
            steps in 1u32..40_000,
            stop_after in proptest::option::of(0usize..400),
        ) {
            let mut ramp = Ramp::new(start, top, accel, steps);
            let mut words = vec![];
            while let Some(word) = ramp.next_word() {
                words.push(word);
                if Some(words.len()) == stop_after {
                    ramp.stop(accel);
                }
            }
            let made: u32 = words.iter().map(|w| w.count()).sum();
            prop_assert!(made == steps || stop_after.is_some_and(|n| n <= words.len()));
            prop_assert!(made <= steps);
            check(&words, start, top, accel);
            check_lengths(&words);
        }
    }
}
