// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A simulated board: step generators, switches and drivers, in simulated time.
//!
//! It knows nothing of the rules. It makes the steps it's given, stops an axis when one of its
//! guards opens as the stop interrupt does, and keeps a record the tests check the rules by.

pub mod sim;

use std::collections::VecDeque;

use heimdahl_core::config::Direction;
use heimdahl_core::machine::{Hardware, Profile};
use heimdahl_core::step::{CLOCK_HZ, StepWord, Stopped};
use heimdahl_core::tmc2209::Chip;

/// The number of axes, as on the SKR Pico.
pub const AXES: usize = 4;

/// The simulated board, with the SKR Pico's inputs and drivers.
pub const PROFILE: Profile<AXES> = Profile {
    name: "sim",
    firmware: env!("CARGO_PKG_VERSION"),
    inputs: &["x_stop", "y_stop", "z_stop", "e0_stop", "probe", "th0"],
    drivers: [0, 2, 1, 3],
    sense: 110,
};

/// The system clock's cycles in a millisecond.
pub const CYCLES_PER_MS: u64 = CLOCK_HZ as u64 / 1_000;

/// One step pulse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// When it started, in cycles.
    pub at: u64,
    pub axis: usize,
    /// The direction pin.
    pub forward: bool,
    /// Whether the driver was on.
    pub enabled: bool,
    /// The inputs open just before it.
    pub open: u8,
}

/// A switch pressed by an axis's travel.
#[derive(Clone, Copy, Debug)]
pub struct Switch {
    pub input: usize,
    pub axis: usize,
    /// Which end of the travel it's at.
    pub end: Direction,
    /// Where it opens, in steps from where the axis was at power on.
    pub at: i64,
}

#[derive(Debug)]
struct Axis {
    running: bool,
    enabled: bool,
    forward: bool,
    guards: u8,
    fifo: VecDeque<StepWord>,
    /// The word being stepped, and the steps of it still to start.
    word: Option<(StepWord, u32)>,
    /// When the next step or word starts.
    next: u64,
    /// Where the axis really is.
    place: i64,
}

/// The board.
#[derive(Debug)]
pub struct Board {
    now: u64,
    axes: [Axis; AXES],
    switches: Vec<Switch>,
    /// The inputs held open by hand.
    held: u8,
    /// The inputs that are open.
    open: u8,
    opened: u8,
    powered: bool,
    chips: [Chip; AXES],
    /// Every step since the last time it was emptied, if it's kept.
    pub steps: Option<Vec<Step>>,
}

impl Board {
    pub fn new() -> Self {
        Self {
            now: 0,
            axes: std::array::from_fn(|_| Axis {
                running: false,
                enabled: false,
                forward: true,
                guards: 0,
                fifo: VecDeque::new(),
                word: None,
                next: 0,
                place: 0,
            }),
            switches: vec![],
            held: 0,
            open: 0,
            opened: 0,
            powered: true,
            chips: PROFILE.drivers.map(Chip::new),
            steps: None,
        }
    }

    /// The simulated time, in cycles.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// The simulated time, in milliseconds.
    pub fn ms(&self) -> u64 {
        self.now / CYCLES_PER_MS
    }

    /// Where an axis really is, in steps from where it was at power on.
    pub fn place(&self, axis: usize) -> i64 {
        self.axes[axis].place
    }

    /// Whether an axis's step generator is on.
    pub fn is_running(&self, axis: usize) -> bool {
        self.axes[axis].running
    }

    pub fn is_enabled(&self, axis: usize) -> bool {
        self.axes[axis].enabled
    }

    /// Whether an axis's direction pin is forward.
    pub fn is_forward(&self, axis: usize) -> bool {
        self.axes[axis].forward
    }

    /// An axis's driver, to break.
    pub fn chip(&mut self, axis: usize) -> &mut Chip {
        &mut self.chips[axis]
    }

    /// Puts a switch where an axis's travel presses it, in place of any it had.
    pub fn place_switch(&mut self, switch: Switch) {
        self.switches.retain(|other| other.input != switch.input);
        self.switches.push(switch);
        self.look();
    }

    /// Opens an input by hand, or lets it go.
    pub fn hold(&mut self, input: usize, open: bool) {
        if open {
            self.held |= 1 << input;
        } else {
            self.held &= !(1 << input);
        }
        self.look();
    }

    /// Turns the motor supply on or off. The drivers forget their settings.
    pub fn power(&mut self, on: bool) {
        self.powered = on;
        if !on {
            self.chips = PROFILE.drivers.map(Chip::new);
        }
    }

    /// Puts bytes on the drivers' wire, and returns the answer.
    pub fn uart(&mut self, bytes: &[u8]) -> Option<[u8; 8]> {
        if !self.powered {
            return None;
        }
        self.chips.iter_mut().find_map(|chip| chip.receive(bytes))
    }

    /// Runs every step generator for a number of cycles.
    pub fn run(&mut self, cycles: u64) {
        let until = self.now + cycles;
        while let Some(index) = self.soonest(until) {
            self.now = self.axes[index].next;
            self.act(index);
        }
        self.now = until;
    }

    /// The axis with the next thing to do before `until`.
    fn soonest(&self, until: u64) -> Option<usize> {
        (0..AXES)
            .filter(|index| {
                let axis = &self.axes[*index];
                axis.running && !self.is_dry(*index) && axis.next < until
            })
            .min_by_key(|index| self.axes[*index].next)
    }

    /// Starts an axis's next step, or its next word.
    fn act(&mut self, index: usize) {
        let axis = &mut self.axes[index];
        let Some((word, left)) = axis.word else {
            axis.word = axis.fifo.pop_front().map(|word| (word, word.count()));
            return;
        };
        if left == 0 {
            axis.word = None;
            return;
        }
        axis.word = Some((word, left - 1));
        axis.next += u64::from(word.period());
        if axis.enabled && self.powered {
            axis.place += if axis.forward { 1 } else { -1 };
        }
        if let Some(steps) = &mut self.steps {
            steps.push(Step {
                at: self.now,
                axis: index,
                forward: axis.forward,
                enabled: axis.enabled,
                open: self.open,
            });
        }
        self.look();
    }

    /// Works out which inputs are open, and stops the axes that the new ones guard.
    fn look(&mut self) {
        let pressed = self.switches.iter().filter(|switch| {
            let place = self.axes[switch.axis].place;
            match switch.end {
                Direction::Plus => place >= switch.at,
                Direction::Minus => place <= switch.at,
            }
        });
        let open = pressed.fold(self.held, |open, switch| open | 1 << switch.input);
        let new = open & !self.open;
        self.open = open;
        self.opened |= new;
        for axis in &mut self.axes {
            if axis.guards & new != 0 {
                axis.running = false;
            }
        }
    }
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

impl Hardware for Board {
    fn open(&self) -> u8 {
        self.open
    }

    fn take_opened(&mut self) -> u8 {
        std::mem::take(&mut self.opened)
    }

    fn enable(&mut self, axis: usize, on: bool) {
        self.axes[axis].enabled = on;
    }

    fn push(&mut self, axis: usize, word: StepWord) {
        let now = self.now;
        let axis = &mut self.axes[axis];
        assert!(axis.fifo.len() < 8, "the FIFO overflowed");
        if axis.fifo.is_empty() && axis.word.is_none() {
            axis.next = axis.next.max(now);
        }
        axis.fifo.push_back(word);
    }

    fn level(&self, axis: usize) -> usize {
        self.axes[axis].fifo.len()
    }

    fn is_dry(&self, axis: usize) -> bool {
        self.axes[axis].fifo.is_empty() && self.axes[axis].word.is_none()
    }

    fn start(&mut self, axis: usize, forward: bool, guards: u8) -> u8 {
        let open = self.open & guards;
        if open == 0 {
            let now = self.now;
            let axis = &mut self.axes[axis];
            axis.forward = forward;
            axis.guards = guards;
            axis.next = now;
            axis.running = true;
        }
        open
    }

    fn halt(&mut self, axis: usize) -> Stopped {
        let axis = &mut self.axes[axis];
        let stopped = Stopped {
            level: axis.fifo.len(),
            // Between two steps, or waiting for a word.
            pc: if axis.word.is_some() { 5 } else { 0 },
            x: axis.word.map_or(0, |(_, left)| left),
        };
        axis.running = false;
        axis.guards = 0;
        axis.fifo.clear();
        axis.word = None;
        stopped
    }
}
