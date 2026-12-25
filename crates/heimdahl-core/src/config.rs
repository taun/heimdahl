// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! An axis's settings. The host owns them, and a reset forgets them.

use crate::command::Error;
use crate::ramp::MAX_ACCEL;
use crate::step::{MAX_SPS, MIN_SPS};

/// A direction of travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Plus,
    Minus,
}

impl Direction {
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text {
            "+" => Ok(Self::Plus),
            "-" => Ok(Self::Minus),
            _ => Err(Error::BadArg),
        }
    }

    pub fn reversed(self) -> Self {
        match self {
            Self::Plus => Self::Minus,
            Self::Minus => Self::Plus,
        }
    }
}

/// The keys `config` takes, in the order of [`Config`]'s fields.
pub const KEYS: [&str; 15] = [
    "current",
    "microsteps",
    "reverse",
    "start",
    "top",
    "accel",
    "min",
    "max",
    "unhomed_max",
    "probe_max",
    "home_dir",
    "home_sps",
    "home_travel",
    "home_backoff",
    "home_pos",
];

/// One axis's settings. 0 is unset for the ones that have to be set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Milliamps RMS.
    pub current: u16,
    pub microsteps: u16,
    /// Turns the motor the other way.
    pub reverse: bool,
    /// The speed it starts and stops at without a ramp.
    pub start: u32,
    pub top: u32,
    pub accel: u32,
    /// The soft limits.
    pub min: i32,
    pub max: i32,
    /// The longest move unhomed, or with a fault on any axis.
    pub unhomed_max: u32,
    /// The longest probe move.
    pub probe_max: u32,
    pub home_dir: Option<Direction>,
    pub home_sps: u32,
    /// How far it seeks before homing fails.
    pub home_travel: u32,
    pub home_backoff: u32,
    /// The position once it's homed.
    pub home_pos: i32,
}

impl Config {
    pub const fn new() -> Self {
        Self {
            current: 0,
            microsteps: 0,
            reverse: false,
            start: 0,
            top: 0,
            accel: 0,
            min: 0,
            max: 0,
            unhomed_max: 0,
            probe_max: 0,
            home_dir: None,
            home_sps: 0,
            home_travel: 0,
            home_backoff: 0,
            home_pos: 0,
        }
    }

    /// Itself with the values given, in the order of [`KEYS`].
    pub fn with(mut self, values: [Option<&str>; KEYS.len()]) -> Result<Self, Error> {
        let [
            current,
            microsteps,
            reverse,
            start,
            top,
            accel,
            min,
            max,
            unhomed_max,
            probe_max,
            home_dir,
            home_sps,
            home_travel,
            home_backoff,
            home_pos,
        ] = values;
        set(&mut self.current, current, |n| n > 0)?;
        set(&mut self.microsteps, microsteps, |n: u16| {
            n.is_power_of_two() && n <= 256
        })?;
        if let Some(text) = reverse {
            self.reverse = flag(text)?;
        }
        let speed = |sps| (MIN_SPS..=MAX_SPS).contains(&sps);
        set(&mut self.start, start, speed)?;
        set(&mut self.top, top, speed)?;
        set(&mut self.accel, accel, |n| (1..=MAX_ACCEL).contains(&n))?;
        set(&mut self.min, min, |_| true)?;
        set(&mut self.max, max, |_| true)?;
        set(&mut self.unhomed_max, unhomed_max, |_| true)?;
        set(&mut self.probe_max, probe_max, |_| true)?;
        if let Some(text) = home_dir {
            self.home_dir = Some(Direction::parse(text)?);
        }
        set(&mut self.home_sps, home_sps, speed)?;
        set(&mut self.home_travel, home_travel, |n| n > 0)?;
        set(&mut self.home_backoff, home_backoff, |n| n > 0)?;
        set(&mut self.home_pos, home_pos, |_| true)?;

        let over_top = |sps: u32| self.top != 0 && sps > self.top;
        if self.min > self.max || over_top(self.start) || over_top(self.home_sps) {
            return Err(Error::BadArg);
        }
        Ok(self)
    }

    /// Whether everything a move needs is set.
    pub fn can_move(&self) -> bool {
        self.current != 0
            && self.microsteps != 0
            && self.start != 0
            && self.top != 0
            && self.accel != 0
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

/// A `0` or a `1`.
pub fn flag(text: &str) -> Result<bool, Error> {
    match text {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(Error::BadArg),
    }
}

fn set<T: core::str::FromStr + Copy>(
    field: &mut T,
    text: Option<&str>,
    good: impl Fn(T) -> bool,
) -> Result<(), Error> {
    if let Some(text) = text {
        *field = text
            .parse()
            .ok()
            .filter(|value| good(*value))
            .ok_or(Error::BadArg)?;
    }
    Ok(())
}
