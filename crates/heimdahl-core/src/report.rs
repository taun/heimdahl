// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The lines heimdahl sends.

use core::fmt::{self, Display, Formatter, Write};

use crate::command::{Error, Which};
use crate::machine::{AxisStatus, Faults, Hardware, Machine, Outcome, Reset, State};

/// The longest line heimdahl sends, with its newline.
pub const MAX: usize = 640;

/// A line to send, without its newline.
pub type Reply = heapless::String<{ MAX - 1 }>;

/// The protocol's version.
const PROTOCOL: u32 = 1;

macro_rules! line {
    ($($arg:tt)*) => {{
        let mut line = Reply::new();
        // The tests check the longest line fits.
        let _ = write!(line, $($arg)*);
        line
    }};
}

pub(crate) fn reply(number: u16, result: Result<(), Error>) -> Reply {
    match result {
        Ok(()) => line!("{number} ok"),
        Err(error) => line!("{number} err {}", error.name()),
    }
}

pub(crate) fn hello<const AXES: usize>(number: u16, machine: &Machine<AXES>) -> Reply {
    let profile = machine.profile();
    let version = env!("CARGO_PKG_VERSION");
    line!(
        "{number} ok protocol={PROTOCOL} firmware={version} board={} axes={AXES} inputs={} reset={}",
        profile.name,
        Joined(',', || profile.inputs.iter().copied()),
        match machine.reset_cause() {
            Reset::PowerOn => "power_on",
            Reset::Pin => "reset_pin",
            Reset::Watchdog => "watchdog",
            Reset::Panic => "panic",
        },
    )
}

pub(crate) fn status<const AXES: usize>(
    number: u16,
    machine: &Machine<AXES>,
    which: Which,
    hw: &impl Hardware,
) -> Reply {
    line!("{number} ok {}", Status { machine, which, hw })
}

pub(crate) fn status_event<const AXES: usize>(
    machine: &Machine<AXES>,
    hw: &impl Hardware,
) -> Reply {
    let which = Which::All;
    line!("! status {}", Status { machine, which, hw })
}

pub(crate) fn end(number: u16, axis: usize, outcome: Outcome, position: i32) -> Reply {
    let result = match outcome {
        Outcome::Done => "done",
        Outcome::Reached => "reached",
        Outcome::Tripped => "tripped",
        Outcome::Stopped => "stopped",
        Outcome::Halted => "halted",
        Outcome::Fault => "fault",
    };
    line!("! end {number} axis={axis} result={result} pos={position}")
}

pub(crate) fn fault<const AXES: usize>(
    machine: &Machine<AXES>,
    axis: usize,
    faults: Faults,
    inputs: u8,
) -> Reply {
    let inputs = names(machine, inputs);
    line!(
        "! fault axis={axis} faults={} inputs={inputs}",
        fault_names(faults)
    )
}

pub(crate) fn cut<const AXES: usize>(machine: &Machine<AXES>, input: u8) -> Reply {
    line!("! cut input={}", names(machine, input))
}

/// Every axis's state, or one's, then the inputs that are open.
struct Status<'a, H, const AXES: usize> {
    machine: &'a Machine<AXES>,
    which: Which,
    hw: &'a H,
}

impl<H: Hardware, const AXES: usize> Display for Status<'_, H, AXES> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let axes = || {
            (0..AXES)
                .filter(|axis| self.which.has(*axis))
                .filter_map(|axis| self.machine.axis(axis, self.hw))
        };
        let state = |axis: AxisStatus| match axis.state {
            State::Disabled => "disabled",
            State::Idle => "idle",
            State::Homing => "homing",
            State::Moving => "moving",
            State::Probing => "probing",
            State::Stopping => "stopping",
            State::Fault => "fault",
        };
        let warnings = |axis: AxisStatus| match (axis.warnings.hot, axis.warnings.open_load) {
            (false, false) => "-",
            (true, false) => "hot",
            (false, true) => "open_load",
            (true, true) => "hot+open_load",
        };
        write!(
            f,
            "state={} pos={} homed={} faults={} warnings={} open={}",
            Joined(',', || axes().map(state)),
            Joined(',', || axes().map(|axis| axis.position)),
            Joined(',', || axes().map(|axis| u8::from(axis.homed))),
            Joined(',', || axes().map(|axis| fault_names(axis.faults))),
            Joined(',', || axes().map(warnings)),
            names(self.machine, self.hw.open()),
        )
    }
}

fn fault_names(faults: Faults) -> impl Display {
    OrDash(move || {
        Faults::NAMES
            .iter()
            .filter(move |(fault, _)| faults.has(*fault))
            .map(|(_, name)| *name)
    })
}

/// The names of a set of inputs.
fn names<const AXES: usize>(machine: &Machine<AXES>, inputs: u8) -> impl Display {
    let all = machine.profile().inputs;
    OrDash(move || {
        all.iter()
            .enumerate()
            .filter(move |(index, _)| inputs >> index & 1 != 0)
            .map(|(_, name)| *name)
    })
}

/// Items with a character between them.
struct Joined<F>(char, F);

impl<F: Fn() -> I, I: Iterator<Item: Display>> Display for Joined<F> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (index, item) in (self.1)().enumerate() {
            if index > 0 {
                f.write_char(self.0)?;
            }
            item.fmt(f)?;
        }
        Ok(())
    }
}

/// Items with a `+` between them, or a `-` if there are none.
struct OrDash<F>(F);

impl<F: Fn() -> I, I: Iterator<Item: Display>> Display for OrDash<F> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if (self.0)().next().is_none() {
            return f.write_char('-');
        }
        Joined('+', &self.0).fmt(f)
    }
}
