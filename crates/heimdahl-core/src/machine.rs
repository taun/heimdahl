// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Every axis, input and driver of one board, and the rules in the spec that tie them together.
//!
//! The firmware and the simulator each give it a [`Hardware`] and drive it the same way:
//!
//! - [`Machine::tick`] every millisecond, from the step feed's interrupt
//! - [`Machine::command`] for each line, sending what it returns
//! - [`Machine::next_event`] after that until it's empty, before the next line
//! - [`Machine::driver_request`] and [`Machine::driver_answer`] whenever the UART is free
//!
//! All of them have to be kept apart, by holding off the step feed's interrupt. Holding off every
//! interrupt instead would hold off the stop too, for as long as a reply takes to write.
//!
//! The hardware stops an axis by itself when a switch that guards it opens. The machine finds
//! out at the next tick, and checks the switches itself in case it didn't.

pub use crate::command::Role;
use crate::command::{Command, Error, Request, Target, Which};
use crate::config::{Config, Direction, KEYS};
use crate::ramp::Ramp;
use crate::report::{self, Reply};
use crate::step::{MIN_SPS, StepQueue, StepWord, Stopped};
use crate::tmc2209::{self, Driver, Settings, Trouble};

/// The most inputs a board can have. A set of inputs is a `u8`, a bit each.
pub const MAX_INPUTS: usize = 8;

/// How long an input has to be closed before its fault can be cleared, in milliseconds.
const RELEASE_MS: u64 = 50;

/// How long a board can outlive an input that cuts its power, in milliseconds.
const CUT_MS: u64 = 200;

/// How long an axis that was stopped short stands still before it moves again, in milliseconds.
/// The start speed is only safe from rest.
const REST_MS: u64 = 20;

/// The host watchdog's time until the host sets one, in milliseconds.
const WATCHDOG_MS: u32 = 1_000;

/// What the machine needs from a board.
pub trait Hardware {
    /// The inputs that are open now, a bit each.
    fn open(&self) -> u8;

    /// The inputs that have opened since the last call, a bit each, however briefly.
    fn take_opened(&mut self) -> u8;

    /// Turns an axis's driver on or off.
    fn enable(&mut self, axis: usize, on: bool);

    /// Puts a word in an axis's FIFO.
    fn push(&mut self, axis: usize, word: StepWord);

    /// How many words are in an axis's FIFO.
    fn level(&self, axis: usize) -> usize;

    /// Whether an axis has made every step it was given.
    fn is_dry(&self, axis: usize) -> bool;

    /// Starts an axis on the words in its FIFO, with the direction pin at `forward`. From here an
    /// input in `guards` opening stops it at once. If one is open already it isn't started, with
    /// no gap between the check and the start, and the ones open are returned.
    fn start(&mut self, axis: usize, forward: bool, guards: u8) -> u8;

    /// Stops an axis at once, says where it was, and leaves its FIFO empty.
    fn halt(&mut self, axis: usize) -> Stopped;
}

/// What's fixed about a board.
#[derive(Clone, Copy, Debug)]
pub struct Profile<const AXES: usize> {
    pub name: &'static str,
    /// The firmware's version.
    pub firmware: &'static str,
    /// Up to [`MAX_INPUTS`].
    pub inputs: &'static [&'static str],
    /// The drivers' UART addresses.
    pub drivers: [u8; AXES],
    /// The drivers' sense resistors, in milliohms.
    pub sense: u16,
}

/// Why an axis is faulted, a bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults(u16);

impl Faults {
    pub const LIMIT: Self = Self(1 << 0);
    pub const PROBE: Self = Self(1 << 1);
    pub const ESTOP: Self = Self(1 << 2);
    /// The host went quiet or closed the port.
    pub const HOST: Self = Self(1 << 3);
    /// Its driver is too hot or shorted.
    pub const DRIVER: Self = Self(1 << 4);
    /// A driver lost its power.
    pub const POWER: Self = Self(1 << 5);
    /// The step feed ran dry in a move.
    pub const FEED: Self = Self(1 << 6);
    pub const HOME: Self = Self(1 << 7);
    /// The board is running after an input should have cut its power.
    pub const CUT: Self = Self(1 << 8);

    /// The ones that an open input causes.
    const INPUTS: Self = Self(Self::LIMIT.0 | Self::PROBE.0 | Self::ESTOP.0);
    /// The ones that an axis can be enabled with, to back off a switch.
    const MINOR: Self = Self(Self::LIMIT.0 | Self::PROBE.0 | Self::HOST.0);

    pub const NAMES: [(Self, &'static str); 9] = [
        (Self::LIMIT, "limit"),
        (Self::PROBE, "probe"),
        (Self::ESTOP, "estop"),
        (Self::HOST, "host_lost"),
        (Self::DRIVER, "driver"),
        (Self::POWER, "power_lost"),
        (Self::FEED, "feed_dry"),
        (Self::HOME, "home_failed"),
        (Self::CUT, "cut_failed"),
    ];

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn has(self, any: Self) -> bool {
        self.0 & any.0 != 0
    }

    fn only(self, these: Self) -> bool {
        self.0 & !these.0 == 0
    }

    fn add(&mut self, these: Self) {
        self.0 |= these.0;
    }

    fn drop(&mut self, these: Self) {
        self.0 &= !these.0;
    }
}

/// Why the board last reset, for `hello`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// The power came on, or dipped.
    PowerOn,
    /// The reset pin.
    Pin,
    Watchdog,
    /// The firmware stopped itself.
    Panic,
}

/// How a move ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Reached,
    Tripped,
    Stopped,
    Halted,
    Fault,
}

/// What an axis is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Disabled,
    Idle,
    Homing,
    Moving,
    Probing,
    Stopping,
    Fault,
}

/// A part of homing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leg {
    /// Off the switch, if it was pressed to begin with.
    Clear,
    /// To the switch, fast.
    Seek,
    Back,
    /// To the switch again, slowly.
    Touch,
    /// Off the switch, to where the position is set.
    Settle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Move,
    Probe,
    Home(Leg),
}

#[derive(Clone, Copy, Debug)]
struct Motion {
    /// The command that asked for it.
    number: u16,
    job: Job,
    ramp: Ramp,
    direction: Direction,
    /// The inputs that stop it.
    guards: u8,
    /// The leg of homing to start once the axis has rested.
    next: Option<Leg>,
    /// How it ends, once something has cut it short and it's ramping down.
    stopping: Option<Outcome>,
}

#[derive(Debug)]
struct Axis {
    config: Config,
    driver: Driver,
    enabled: bool,
    homed: bool,
    /// It has homed since a reset or a change to which way it goes, so it can seek fast.
    proven: bool,
    faults: Faults,
    /// The inputs behind the faults.
    tripped: u8,
    /// Its faults and the inputs behind them when the last one came, if the host hasn't heard.
    /// They're kept apart since a `clear` can come first.
    unreported: Option<(Faults, u8)>,
    /// Where it is once every step given to the FIFO is made.
    position: i32,
    queue: StepQueue,
    motion: Option<Motion>,
    /// The end of a move the host hasn't heard of.
    ended: Option<(u16, Outcome)>,
    /// When it has rested, if it was stopped short.
    rested: u64,
}

impl Axis {
    const fn new(address: u8) -> Self {
        Self {
            config: Config::new(),
            driver: Driver::new(address),
            enabled: false,
            homed: false,
            proven: false,
            faults: Faults(0),
            tripped: 0,
            unreported: None,
            position: 0,
            queue: StepQueue::new(),
            motion: None,
            ended: None,
            rested: 0,
        }
    }

    fn state(&self) -> State {
        match self.motion {
            Some(motion) if motion.stopping.is_some() => State::Stopping,
            Some(motion) => match motion.job {
                Job::Move => State::Moving,
                Job::Probe => State::Probing,
                Job::Home(_) => State::Homing,
            },
            None if !self.enabled => State::Disabled,
            // The host hasn't heard, so it takes nothing yet. After a halt that's until it rests.
            None if self.ended.is_some() => State::Stopping,
            None if !self.faults.is_empty() => State::Fault,
            None => State::Idle,
        }
    }

    /// Whether it's in a move, or the host hasn't heard that it's over.
    fn is_busy(&self) -> bool {
        self.motion.is_some() || self.ended.is_some()
    }

    /// Whether it can take a new move, but for its faults.
    fn is_free(&self) -> Result<(), Error> {
        if self.is_busy() {
            Err(Error::Busy)
        } else if !self.enabled {
            Err(Error::Disabled)
        } else if !self.driver.is_ready() {
            Err(Error::Driver)
        } else {
            Ok(())
        }
    }

    fn advance(&mut self, steps: u32, direction: Direction) {
        let steps = steps.cast_signed();
        self.position = self.position.wrapping_add(match direction {
            Direction::Plus => steps,
            Direction::Minus => steps.wrapping_neg(),
        });
    }

    fn latch(&mut self, faults: Faults, inputs: u8) {
        self.faults.add(faults);
        self.tripped |= inputs;
        self.unreported = Some((self.faults, self.tripped));
    }
}

#[derive(Clone, Copy, Debug)]
struct Input {
    role: Option<Role>,
    cuts_power: bool,
    /// When it was last seen open.
    last_open: Option<u64>,
    /// When it opened, if it should have cut the power.
    cut: Option<u64>,
}

/// One axis, for a report.
#[derive(Clone, Copy, Debug)]
pub struct AxisStatus {
    pub state: State,
    /// The steps made, to within the word being stepped if it's moving.
    pub position: i32,
    pub homed: bool,
    pub faults: Faults,
    pub warnings: tmc2209::Warnings,
}

/// The board, as the host sees it.
#[derive(Debug)]
pub struct Machine<const AXES: usize> {
    profile: Profile<AXES>,
    /// Why the board last reset.
    reset: Reset,
    axes: [Axis; AXES],
    inputs: [Input; MAX_INPUTS],
    now: u64,
    /// When the host last sent a command.
    heard: u64,
    watchdog: u32,
    /// How often to report while something moves, or 0 for never.
    report_ms: u64,
    reported: u64,
    report_due: bool,
    /// Inputs that cut the power and have opened, that the host hasn't heard of.
    cuts: u8,
    /// The axis whose driver was last asked something.
    asked: usize,
    leaving: bool,
}

impl<const AXES: usize> Machine<AXES> {
    /// A board just out of a reset caused by `reset`, with every driver off.
    pub fn new(profile: Profile<AXES>, reset: Reset) -> Self {
        const { assert!(AXES > 0 && AXES <= 8) };
        Self {
            axes: profile.drivers.map(Axis::new),
            profile,
            reset,
            inputs: [Input {
                role: None,
                cuts_power: false,
                last_open: None,
                cut: None,
            }; MAX_INPUTS],
            now: 0,
            heard: 0,
            watchdog: WATCHDOG_MS,
            report_ms: 0,
            reported: 0,
            report_due: false,
            cuts: 0,
            asked: 0,
            leaving: false,
        }
    }

    /// Whether the last command was to go to the bootloader, once its reply is out.
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    pub fn profile(&self) -> &Profile<AXES> {
        &self.profile
    }

    pub fn reset_cause(&self) -> Reset {
        self.reset
    }

    pub fn axis(&self, axis: usize, hw: &impl Hardware) -> Option<AxisStatus> {
        let state = self.axes.get(axis)?;
        let position = state.motion.map_or(state.position, |motion| {
            let waiting = state.queue.waiting(hw.level(axis)).cast_signed();
            state.position.wrapping_add(match motion.direction {
                Direction::Plus => waiting.wrapping_neg(),
                Direction::Minus => waiting,
            })
        });
        Some(AxisStatus {
            state: state.state(),
            position,
            homed: state.homed,
            faults: state.faults,
            warnings: state.driver.warnings(),
        })
    }

    // What runs every millisecond.

    /// Looks at the inputs, feeds every moving axis, ends the moves that are over and checks the
    /// host is there. `now` is in milliseconds.
    pub fn tick(&mut self, now: u64, hw: &mut impl Hardware) {
        self.now = now;
        self.look(hw);
        for index in 0..AXES {
            let Some(motion) = self.axes[index].motion else {
                continue;
            };
            if let Some(leg) = motion.next {
                if let Some(outcome) = motion.stopping {
                    self.end(index, outcome);
                } else if now >= self.axes[index].rested {
                    if self.home_limit(index).unwrap_or(0) & hw.open() != 0 {
                        self.home_leg(index, motion, leg, hw);
                    } else {
                        // It was a glitch, and not where the switch is.
                        self.fault(index, Faults::HOME, 0, hw);
                    }
                }
            } else if !hw.is_dry(index) {
                self.fill(index, hw);
            } else if motion.ramp.left() > 0 {
                self.fault(index, Faults::FEED, 0, hw);
            } else {
                self.settle(index, hw);
                self.arrive(index, motion, hw);
            }
        }
        if self.is_moving() {
            if now.saturating_sub(self.heard) > u64::from(self.watchdog) {
                self.lose_host();
            }
            if self.report_ms > 0 && now.saturating_sub(self.reported) >= self.report_ms {
                self.reported = now;
                self.report_due = true;
            }
        }
        let cut = |input: &Input| input.cut.is_some_and(|at| now.saturating_sub(at) >= CUT_MS);
        if self.inputs.iter().any(cut) {
            self.fault_all(Faults::CUT);
        }
    }

    /// The host closed the port.
    pub fn host_closed(&mut self) {
        if self.is_moving() {
            self.lose_host();
        }
    }

    fn is_moving(&self) -> bool {
        self.axes.iter().any(|axis| axis.motion.is_some())
    }

    /// Acts on every input that's open, or has been since the last look.
    fn look(&mut self, hw: &mut impl Hardware) {
        let seen = hw.take_opened() | hw.open();
        let mut estops = 0;
        for (index, input) in self.inputs.iter_mut().enumerate() {
            let bit = 1 << index;
            if seen & bit == 0 {
                continue;
            }
            input.last_open = Some(self.now);
            if input.cuts_power && input.cut.is_none() {
                input.cut = Some(self.now);
                self.cuts |= bit;
            }
            if input.role == Some(Role::Estop) {
                estops |= bit;
            }
        }
        let latched = |axis: &Axis| axis.faults.has(Faults::ESTOP);
        if estops != 0 && !self.axes.iter().all(latched) {
            self.drop_all(Faults::ESTOP, estops, hw);
        }
        for index in 0..AXES {
            if let Some(motion) = self.axes[index].motion
                && seen & motion.guards != 0
            {
                self.trip(index, motion, seen & motion.guards, hw);
            }
        }
    }

    /// Ends a motion, or a leg of it, that one of its guards has stopped.
    fn trip(&mut self, index: usize, motion: Motion, open: u8, hw: &mut impl Hardware) {
        let mut faults = Faults::default();
        let mut inputs = 0;
        let mut touched = false;
        for (at, input) in self.inputs.iter().enumerate() {
            let bit = 1 << at;
            if open & bit == 0 {
                continue;
            }
            let fault = match (input.role, motion.job) {
                (Some(Role::Limit(..)), Job::Home(Leg::Seek | Leg::Touch))
                    if self.home_limit(index) == Some(bit) =>
                {
                    None
                }
                (Some(Role::Probe(..)), Job::Probe) => None,
                (Some(Role::Probe(..)), _) => Some(Faults::PROBE),
                _ => Some(Faults::LIMIT),
            };
            match fault {
                Some(fault) => {
                    faults.add(fault);
                    inputs |= bit;
                }
                None => touched = true,
            }
        }
        if !faults.is_empty() {
            self.fault(index, faults, inputs, hw);
        } else if touched {
            self.settle(index, hw);
            match (motion.job, motion.stopping) {
                (Job::Home(Leg::Seek), None) => self.rest(index, Leg::Back),
                (Job::Home(Leg::Touch), None) => self.rest(index, Leg::Settle),
                (Job::Home(_), Some(outcome)) => self.end(index, outcome),
                _ => self.end(index, Outcome::Tripped),
            }
        }
    }

    /// Waits for an axis that a switch stopped to stand still, before the next leg of homing.
    fn rest(&mut self, index: usize, leg: Leg) {
        if let Some(motion) = &mut self.axes[index].motion {
            motion.next = Some(leg);
            // The switch is still pressed. The next leg checks its own.
            motion.guards = 0;
        }
    }

    /// Ends a motion, or a leg of it, that has made all its steps.
    fn arrive(&mut self, index: usize, motion: Motion, hw: &mut impl Hardware) {
        if let Some(outcome) = motion.stopping {
            return self.end(index, outcome);
        }
        let leg = match motion.job {
            Job::Move => return self.end(index, Outcome::Done),
            Job::Probe => return self.end(index, Outcome::Reached),
            Job::Home(leg) => leg,
        };
        let pressed = self.home_limit(index).unwrap_or(0) & hw.open() != 0;
        match leg {
            Leg::Clear if !pressed => self.home_leg(index, motion, Leg::Seek, hw),
            Leg::Back if !pressed => self.home_leg(index, motion, Leg::Touch, hw),
            Leg::Settle if !pressed => {
                let axis = &mut self.axes[index];
                axis.position = axis.config.home_pos;
                axis.homed = true;
                axis.proven = true;
                self.end(index, Outcome::Done);
            }
            // The switch wasn't found, or didn't let go.
            _ => self.fault(index, Faults::HOME, 0, hw),
        }
    }

    /// Gives an axis's FIFO all it has room for.
    fn fill(&mut self, index: usize, hw: &mut impl Hardware) {
        let axis = &mut self.axes[index];
        let Some(mut motion) = axis.motion else {
            return;
        };
        loop {
            let mut ramp = motion.ramp;
            let Some(word) = ramp.next_word() else { break };
            if !axis.queue.has_room(hw.level(index), word) {
                break;
            }
            hw.push(index, word);
            axis.queue.push(word);
            axis.advance(word.count(), motion.direction);
            motion.ramp = ramp;
        }
        axis.motion = Some(motion);
    }

    /// Stops an axis and takes back the steps it never made. Its motion stays, for the caller to
    /// end. Returns whether it was going faster than it can stop from.
    fn settle(&mut self, index: usize, hw: &mut impl Hardware) -> bool {
        let dry = hw.is_dry(index);
        let stopped = hw.halt(index);
        let axis = &mut self.axes[index];
        let Some(motion) = axis.motion else {
            return false;
        };
        if !dry || motion.ramp.left() > 0 {
            axis.rested = self.now + REST_MS;
        }
        let unmade = axis.queue.unmade(stopped);
        axis.advance(unmade, motion.direction.reversed());
        let start = StepWord::new(axis.config.start, 1);
        let fast = start.is_some_and(|start| axis.queue.outruns(stopped.level, start));
        axis.queue = StepQueue::new();
        fast
    }

    fn end(&mut self, index: usize, outcome: Outcome) {
        let axis = &mut self.axes[index];
        if let Some(motion) = axis.motion.take() {
            axis.ended = Some((motion.number, outcome));
        }
    }

    // Faults.

    /// Halts an axis, unhomes it, latches a fault and ramps every other axis to a stop.
    fn fault(&mut self, index: usize, faults: Faults, inputs: u8, hw: &mut impl Hardware) {
        self.settle(index, hw);
        self.end(index, Outcome::Fault);
        let axis = &mut self.axes[index];
        axis.homed = false;
        axis.latch(faults, inputs);
        self.ramp_down(Which::All, Outcome::Stopped);
    }

    /// Halts and unhomes every axis, turns every driver off and latches a fault on all of them.
    fn drop_all(&mut self, faults: Faults, inputs: u8, hw: &mut impl Hardware) {
        for index in 0..AXES {
            self.settle(index, hw);
            self.end(index, Outcome::Fault);
            self.disable(index, hw);
            self.axes[index].latch(faults, inputs);
        }
    }

    /// Ramps every axis to a stop and latches a fault on all of them.
    fn fault_all(&mut self, faults: Faults) {
        for axis in &mut self.axes {
            if !axis.faults.has(faults) {
                axis.latch(faults, 0);
            }
        }
        self.ramp_down(Which::All, Outcome::Fault);
    }

    fn lose_host(&mut self) {
        self.fault_all(Faults::HOST);
    }

    fn ramp_down(&mut self, which: Which, outcome: Outcome) {
        for (index, axis) in self.axes.iter_mut().enumerate() {
            if let Some(motion) = axis.motion.as_mut().filter(|_| which.has(index))
                && motion.stopping.is_none()
            {
                // A move can be gentler than this, but a stop can't wait for it.
                motion.ramp.stop(axis.config.accel);
                motion.stopping = Some(outcome);
            }
        }
    }

    /// Turns a driver off. An axis with no power can be moved by hand, so it isn't homed.
    fn disable(&mut self, index: usize, hw: &mut impl Hardware) {
        hw.enable(index, false);
        self.axes[index].enabled = false;
        self.axes[index].homed = false;
    }

    // The drivers' UART.

    /// The next thing to send a driver, and its axis.
    pub fn driver_request(&mut self) -> Option<(usize, tmc2209::Request)> {
        (1..=AXES).find_map(|after| {
            let index = (self.asked + after) % AXES;
            let request = self.axes[index].driver.request(self.now)?;
            self.asked = index;
            Some((index, request))
        })
    }

    /// Takes a driver's answer to the last request, or `None` if it has none.
    pub fn driver_answer(&mut self, answer: Option<&[u8; 8]>, hw: &mut impl Hardware) {
        let index = self.asked;
        let trouble = self.axes[index].driver.answer(self.now, answer);
        if trouble == Some(Trouble::Lost) {
            // They share a supply, so none of them can be trusted to have its settings.
            for axis in &mut self.axes {
                axis.driver.restart();
            }
        }
        match trouble {
            Some(Trouble::Lost) if self.axes.iter().any(|axis| axis.enabled) => {
                self.drop_all(Faults::POWER, 0, hw);
            }
            Some(Trouble::Failed) if self.axes[index].enabled => {
                self.fault(index, Faults::DRIVER, 0, hw);
                self.disable(index, hw);
            }
            _ => {}
        }
    }

    // The host.

    /// Does what a line asks, and returns the reply.
    pub fn command(&mut self, line: &[u8], hw: &mut impl Hardware) -> Reply {
        let Some(request) = Request::parse(line, AXES) else {
            return report::reply(0, Err(Error::BadLine));
        };
        self.heard = self.now;
        self.look(hw);
        let number = request.number;
        match request.command {
            Ok(Command::Hello) => report::hello(number, self),
            Ok(Command::Status(which)) => report::status(number, self, which, hw),
            Ok(command) => report::reply(number, self.act(number, command, hw)),
            Err(error) => report::reply(number, Err(error)),
        }
    }

    /// The next event, if there's one to send.
    pub fn next_event(&mut self, hw: &impl Hardware) -> Option<Reply> {
        if self.cuts != 0 {
            let input = self.cuts & self.cuts.wrapping_neg();
            self.cuts &= !input;
            return Some(report::cut(self, input));
        }
        for index in 0..AXES {
            if let Some((faults, inputs)) = self.axes[index].unreported.take() {
                return Some(report::fault(self, index, faults, inputs));
            }
        }
        for index in 0..AXES {
            // Until this goes out the axis is busy, so it rests.
            let axis = &mut self.axes[index];
            if self.now >= axis.rested
                && let Some((number, outcome)) = axis.ended.take()
            {
                return Some(report::end(number, index, outcome, axis.position));
            }
        }
        core::mem::take(&mut self.report_due).then(|| report::status_event(self, hw))
    }

    fn act(
        &mut self,
        number: u16,
        command: Command<'_>,
        hw: &mut impl Hardware,
    ) -> Result<(), Error> {
        if self.leaving {
            return Err(Error::Busy);
        }
        match command {
            Command::Hello | Command::Status(_) | Command::Ping => Ok(()),
            Command::Config(axis, values) => self.configure(axis, values),
            Command::Input {
                name,
                role,
                cuts_power,
            } => self.assign(name, role, cuts_power, hw),
            Command::Watchdog(ms) => {
                self.all_disabled()?;
                self.watchdog = ms;
                Ok(())
            }
            Command::Report(hz) => {
                self.report_ms = 1_000_u64.checked_div(u64::from(hz)).unwrap_or(0);
                Ok(())
            }
            Command::Enable(axis) => self.enable(axis, hw),
            Command::Disable(axis) => {
                if self.axes[axis].is_busy() {
                    return Err(Error::Busy);
                }
                self.disable(axis, hw);
                Ok(())
            }
            Command::Home(axis) => self.home(number, axis, hw),
            Command::Move {
                axis,
                target,
                sps,
                accel,
            } => self.start_move(number, axis, target, (sps, accel), hw),
            Command::Probe { axis, to, sps } => self.start_probe(number, axis, to, sps, hw),
            Command::Stop(which) => {
                self.ramp_down(which, Outcome::Stopped);
                Ok(())
            }
            Command::Halt(which) => {
                self.halt(which, hw);
                Ok(())
            }
            Command::Clear(which) => self.clear(which),
            Command::Bootloader => self.leave(hw),
        }
    }

    fn configure(&mut self, index: usize, values: [Option<&str>; KEYS.len()]) -> Result<(), Error> {
        let axis = &mut self.axes[index];
        if axis.is_busy() {
            return Err(Error::Busy);
        }
        match axis.state() {
            State::Disabled | State::Idle => {}
            State::Fault => return Err(Error::Faulted),
            _ => return Err(Error::Busy),
        }
        let config = axis.config.with(values)?;
        let turned =
            (config.microsteps, config.reverse) != (axis.config.microsteps, axis.config.reverse);
        if turned && axis.enabled {
            return Err(Error::Busy);
        }
        if config.current != 0 {
            // The current is checked even if the microsteps are still to come.
            let microsteps = config.microsteps.max(1);
            let settings = Settings::new(config.current, microsteps, self.profile.sense);
            let settings = settings.ok_or(Error::BadArg)?;
            if config.microsteps != 0 {
                axis.driver.set(settings);
            }
        }
        if turned || config.home_dir != axis.config.home_dir {
            axis.proven = false;
        }
        axis.config = config;
        Ok(())
    }

    fn all_disabled(&self) -> Result<(), Error> {
        if self.axes.iter().any(|axis| axis.enabled || axis.is_busy()) {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }

    fn assign(
        &mut self,
        name: &str,
        role: Option<Role>,
        cuts_power: bool,
        hw: &impl Hardware,
    ) -> Result<(), Error> {
        self.all_disabled()?;
        let index = self.profile.inputs.iter().position(|input| *input == name);
        let index = index.ok_or(Error::BadArg)?;
        let input = self.inputs.get_mut(index).ok_or(Error::BadArg)?;
        let moved = input.role != role;
        input.role = role;
        input.cuts_power = cuts_power;
        // It's open and the board is running, so it doesn't cut the power.
        if cuts_power && hw.open() >> index & 1 != 0 {
            input.cut = Some(self.now);
            self.cuts |= 1 << index;
            self.fault_all(Faults::CUT);
        }
        if moved {
            for axis in &mut self.axes {
                axis.proven = false;
            }
        }
        Ok(())
    }

    fn enable(&mut self, index: usize, hw: &mut impl Hardware) -> Result<(), Error> {
        let axis = &mut self.axes[index];
        if axis.is_busy() {
            return Err(Error::Busy);
        }
        if axis.enabled {
            return Ok(());
        }
        if !axis.faults.only(Faults::MINOR) {
            return Err(Error::Faulted);
        }
        if !axis.config.can_move() {
            return Err(Error::NotConfigured);
        }
        if !axis.driver.is_ready() {
            return Err(Error::Driver);
        }
        axis.enabled = true;
        hw.enable(index, true);
        Ok(())
    }

    fn halt(&mut self, which: Which, hw: &mut impl Hardware) {
        for index in 0..AXES {
            if which.has(index) && self.axes[index].motion.is_some() {
                // A halt at speed can lose steps.
                if self.settle(index, hw) {
                    self.axes[index].homed = false;
                }
                self.end(index, Outcome::Halted);
            }
        }
    }

    fn clear(&mut self, which: Which) -> Result<(), Error> {
        let mut result = Ok(());
        for index in 0..AXES {
            if !which.has(index) {
                continue;
            }
            if self.axes[index].is_busy() {
                result = Err(Error::Busy);
                continue;
            }
            let (inputs, faults) = self.unreleased(self.axes[index].tripped);
            let axis = &mut self.axes[index];
            axis.faults.drop(Faults::INPUTS);
            axis.faults.add(faults);
            axis.tripped = inputs;
            axis.faults.drop(Faults::HOST);
            axis.faults.drop(Faults::FEED);
            axis.faults.drop(Faults::HOME);
            if axis.driver.is_ready() || axis.driver.is_unset() {
                axis.faults.drop(Faults::DRIVER);
                axis.faults.drop(Faults::POWER);
            }
            if axis.faults.has(Faults::INPUTS) {
                result = Err(Error::Tripped);
            } else if !axis.faults.is_empty() {
                result = Err(Error::Faulted);
            }
        }
        result
    }

    /// Which of these inputs haven't been closed long enough, and the faults they cause. One
    /// with no job any more doesn't count.
    fn unreleased(&self, tripped: u8) -> (u8, Faults) {
        let mut inputs = 0;
        let mut faults = Faults::default();
        for (index, input) in self.inputs.iter().enumerate() {
            let bit = 1 << index;
            let released = input
                .last_open
                .is_none_or(|at| self.now.saturating_sub(at) >= RELEASE_MS);
            if tripped & bit == 0 || released {
                continue;
            }
            let Some(role) = input.role else { continue };
            inputs |= bit;
            faults.add(match role {
                Role::Limit(..) => Faults::LIMIT,
                Role::Probe(..) => Faults::PROBE,
                Role::Estop => Faults::ESTOP,
            });
        }
        (inputs, faults)
    }

    fn leave(&mut self, hw: &mut impl Hardware) -> Result<(), Error> {
        for axis in &self.axes {
            if axis.is_busy() {
                return Err(Error::Busy);
            }
            match axis.state() {
                State::Disabled | State::Idle => {}
                State::Fault => return Err(Error::Faulted),
                _ => return Err(Error::Busy),
            }
        }
        for index in 0..AXES {
            self.disable(index, hw);
        }
        self.leaving = true;
        Ok(())
    }

    // Moves.

    fn start_move(
        &mut self,
        number: u16,
        index: usize,
        target: Target,
        (sps, accel): (Option<u32>, Option<u32>),
        hw: &mut impl Hardware,
    ) -> Result<(), Error> {
        let axis = &self.axes[index];
        axis.is_free()?;
        let config = axis.config;
        let target = match target {
            Target::To(to) => to,
            Target::By(by) => axis.position.checked_add(by).ok_or(Error::SoftLimit)?,
        };
        let (direction, steps) = way(axis.position, target);
        let accel = accel.unwrap_or(config.accel);
        if accel == 0 || sps.is_some_and(|sps| sps < MIN_SPS) {
            return Err(Error::BadArg);
        }
        if !axis.faults.is_empty() && !self.is_away(index, direction) {
            return Err(Error::Faulted);
        }
        let faulted = self.any_faulted();
        let top = if faulted || !axis.homed {
            // It only creeps.
            let top = sps.unwrap_or(config.start);
            if top > config.start || steps > config.unhomed_max {
                return Err(if faulted {
                    Error::Faulted
                } else {
                    Error::NotHomed
                });
            }
            top
        } else {
            let top = sps.unwrap_or(config.top);
            if top > config.top {
                return Err(Error::TooFast);
            }
            top
        };
        // One that's outside its limits can creep back a part of the way.
        let nearer = match direction {
            Direction::Plus => axis.position < config.min && target < config.min,
            Direction::Minus => axis.position > config.max && target > config.max,
        };
        let inside = (config.min..=config.max).contains(&target);
        if axis.homed && !inside && !(faulted && nearer) {
            return Err(Error::SoftLimit);
        }
        if accel > config.accel {
            return Err(Error::TooFast);
        }
        let ramp = Ramp::new(config.start, top, accel, steps);
        self.begin(number, index, Job::Move, direction, ramp, hw)
    }

    /// Whether any axis has a fault. They carry one tool, so then none of them does more than creep.
    fn any_faulted(&self) -> bool {
        self.axes.iter().any(|axis| !axis.faults.is_empty())
    }

    /// Whether an axis's only faults are from switches, and `direction` is away from all of them.
    fn is_away(&self, index: usize, direction: Direction) -> bool {
        let axis = &self.axes[index];
        let mut tripped = self.inputs.iter().enumerate();
        axis.faults.only(Faults(Faults::LIMIT.0 | Faults::PROBE.0)) && tripped.all(|(at, input)| {
            axis.tripped >> at & 1 == 0
                || matches!(input.role, Some(Role::Limit(axis, guards) | Role::Probe(axis, guards))
                        if axis == index && guards == direction.reversed())
        })
    }

    fn start_probe(
        &mut self,
        number: u16,
        index: usize,
        to: i32,
        sps: u32,
        hw: &mut impl Hardware,
    ) -> Result<(), Error> {
        let axis = &self.axes[index];
        axis.is_free()?;
        if self.any_faulted() {
            return Err(Error::Faulted);
        }
        let config = axis.config;
        let (direction, steps) = way(axis.position, to);
        let probe = Some(Role::Probe(index, direction));
        if !self.inputs.iter().any(|input| input.role == probe) {
            return Err(Error::NotConfigured);
        }
        if !axis.homed {
            return Err(Error::NotHomed);
        }
        if sps < MIN_SPS {
            return Err(Error::BadArg);
        }
        if sps > config.start {
            return Err(Error::TooFast);
        }
        if steps > config.probe_max {
            return Err(Error::ProbeMax);
        }
        if !(config.min..=config.max).contains(&to) {
            return Err(Error::SoftLimit);
        }
        let ramp = Ramp::new(sps, sps, config.accel, steps);
        self.begin(number, index, Job::Probe, direction, ramp, hw)
    }

    fn home(&mut self, number: u16, index: usize, hw: &mut impl Hardware) -> Result<(), Error> {
        let axis = &self.axes[index];
        axis.is_free()?;
        if self.any_faulted() {
            return Err(Error::Faulted);
        }
        let config = axis.config;
        let limit = self.home_limit(index).ok_or(Error::NotConfigured)?;
        if config.home_sps == 0 || config.home_travel == 0 || config.home_backoff == 0 {
            return Err(Error::NotConfigured);
        }
        let leg = if hw.open() & limit != 0 {
            Leg::Clear
        } else {
            Leg::Seek
        };
        let (direction, ramp) = self.leg(index, leg);
        self.begin(number, index, Job::Home(leg), direction, ramp, hw)?;
        self.axes[index].homed = false;
        Ok(())
    }

    /// The input that an axis homes to: the only limit it has in that direction.
    fn home_limit(&self, index: usize) -> Option<u8> {
        let limit = Role::Limit(index, self.axes[index].config.home_dir?);
        let mut limits = self.inputs.iter().enumerate();
        let (at, _) = limits.find(|(_, input)| input.role == Some(limit))?;
        let another = limits.any(|(_, input)| input.role == Some(limit));
        (!another).then_some(1 << at)
    }

    /// Which way a leg of homing goes, and how far and fast.
    fn leg(&self, index: usize, leg: Leg) -> (Direction, Ramp) {
        let axis = &self.axes[index];
        let config = axis.config;
        let home = config.home_dir.unwrap_or(Direction::Minus);
        let (direction, top, steps) = match leg {
            Leg::Clear | Leg::Back | Leg::Settle => {
                (home.reversed(), config.start, config.home_backoff)
            }
            Leg::Seek if axis.proven => (home, config.home_sps, config.home_travel),
            // It may be going the wrong way, or not know its steps.
            Leg::Seek => (home, config.home_sps.min(config.start), config.home_travel),
            // It's just backed off, so the switch is close.
            Leg::Touch => (home, config.start, config.home_backoff.saturating_mul(2)),
        };
        (direction, Ramp::new(config.start, top, config.accel, steps))
    }

    /// Starts the next leg of homing.
    fn home_leg(&mut self, index: usize, last: Motion, leg: Leg, hw: &mut impl Hardware) {
        let (direction, ramp) = self.leg(index, leg);
        let motion = Motion {
            job: Job::Home(leg),
            direction,
            ramp,
            guards: self.guards(index, direction),
            next: None,
            ..last
        };
        let open = self.go(index, motion, hw);
        if open != 0 {
            self.trip(index, motion, open, hw);
        }
    }

    /// Starts a motion the host asked for.
    fn begin(
        &mut self,
        number: u16,
        index: usize,
        job: Job,
        direction: Direction,
        ramp: Ramp,
        hw: &mut impl Hardware,
    ) -> Result<(), Error> {
        let guards = self.guards(index, direction);
        if ramp.left() == 0 {
            if job == Job::Probe && hw.open() & guards != 0 {
                return Err(Error::Tripped);
            }
            let outcome = match job {
                Job::Probe => Outcome::Reached,
                _ => Outcome::Done,
            };
            self.axes[index].ended = Some((number, outcome));
            return Ok(());
        }
        let motion = Motion {
            number,
            job,
            ramp,
            direction,
            guards,
            next: None,
            stopping: None,
        };
        if self.go(index, motion, hw) != 0 {
            self.settle(index, hw);
            self.axes[index].motion = None;
            return Err(Error::Tripped);
        }
        Ok(())
    }

    /// Starts a motion, or returns the guards that are open.
    fn go(&mut self, index: usize, motion: Motion, hw: &mut impl Hardware) -> u8 {
        self.axes[index].motion = Some(motion);
        self.fill(index, hw);
        let forward = (motion.direction == Direction::Plus) != self.axes[index].config.reverse;
        hw.start(index, forward, motion.guards)
    }

    /// The inputs that stop an axis going in `direction`.
    fn guards(&self, index: usize, direction: Direction) -> u8 {
        let mut guards = 0;
        for (at, input) in self.inputs.iter().enumerate() {
            let guarding = match input.role {
                Some(Role::Limit(axis, guarded) | Role::Probe(axis, guarded)) => {
                    axis == index && guarded == direction
                }
                Some(Role::Estop) => true,
                None => false,
            };
            guards |= u8::from(guarding) << at;
        }
        guards
    }
}

/// The direction from one position to another, and how many steps it is.
fn way(from: i32, to: i32) -> (Direction, u32) {
    let direction = if to < from {
        Direction::Minus
    } else {
        Direction::Plus
    };
    (direction, from.abs_diff(to))
}
