// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Runs the suite against a simulated bench, to test the suite itself: that a good board passes,
//! and that a bad one doesn't.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use heimdahl_core::line::{Line, Lines};
use heimdahl_core::machine::Reset;
use heimdahl_core::tmc2209::Chip;
use heimdahl_hil_suite::port::{Link, Port};
use heimdahl_hil_suite::rig::Rig;
use heimdahl_hil_suite::{checks, stop};
use heimdahl_sim::sim::Sim;
use heimdahl_sim::{AXES, CYCLES_PER_MS, Step};

const CYCLES_PER_US: u64 = CYCLES_PER_MS / 1_000;

/// How long the watchdog gives a stuck task.
const WATCHDOG_MS: u32 = 100;

/// The most replies USB takes in a millisecond.
const REPLIES_PER_MS: usize = 19;

/// How a board can be broken.
#[derive(Clone, Copy, PartialEq)]
enum Flaw {
    None,
    /// It loses a step in every thousand.
    LosesSteps,
    /// It doesn't notice DTR.
    IgnoresDtr,
    /// It takes 50 µs to stop.
    StopsLate,
    /// Axis 0's and axis 1's wires of a kind are swapped.
    SwapsSwitches,
    SwapsEnables,
    SwapsDirections,
}

struct Bench {
    sim: Sim,
    flaw: Flaw,
    /// Goes up with each reset, which closes the ports opened before it.
    resets: u32,
    lines: Lines,
    /// What the host has sent, and what it hasn't read.
    input: Vec<u8>,
    output: Vec<u8>,
    /// Where the steps have put each axis, by the direction pins.
    counts: [i32; AXES],
    /// How long the executor is still stuck for, and the reply it owes after.
    wedged: u32,
    owed: String,
    stalled: u32,
    /// The axis and count the fixture is timing, and what it has timed.
    record: Option<(usize, usize)>,
    periods: Vec<u64>,
    fixture_output: Vec<u8>,
}

impl Bench {
    fn run_ms(&mut self) {
        if self.stalled > 0 {
            self.stalled -= 1;
            self.sim.board.run(CYCLES_PER_MS);
        } else {
            self.sim.run_ms();
        }
        self.count();
        if self.wedged > 0 {
            self.wedged -= 1;
            if self.wedged == 0 {
                let owed = std::mem::take(&mut self.owed);
                self.say(&owed);
            }
            return;
        }
        self.talk();
    }

    /// Answers the host, until something holds the executor or USB is full.
    fn talk(&mut self) {
        let input = std::mem::take(&mut self.input);
        let mut replies = 0;
        for (at, byte) in input.iter().enumerate() {
            let Some(line) = self.lines.push(*byte) else {
                continue;
            };
            let line = line.unwrap_or_default().to_vec();
            self.answer(&line);
            replies += 1;
            if self.wedged == 0 {
                self.send_events();
            }
            if self.wedged > 0 || replies == REPLIES_PER_MS {
                self.input = input[at + 1..].to_vec();
                return;
            }
        }
        self.send_events();
    }

    fn send_events(&mut self) {
        while let Some(event) = self.sim.event() {
            self.say(&event);
        }
    }

    fn say(&mut self, line: &str) {
        self.output.extend(line.as_bytes());
        self.output.push(b'\n');
    }

    fn answer(&mut self, line: &[u8]) {
        let text = str::from_utf8(line).unwrap();
        let (number, command) = text.split_once(' ').unwrap();
        let command = Line::parse(command.as_bytes()).unwrap();
        let ok = format!("{number} ok");
        let ms = command.number::<u32>("ms").unwrap_or(0);
        match command.verb {
            "watch" => self.say(&ok),
            "tick" => self.say(&format!("{ok} us=100")),
            "stall" => {
                self.stalled = ms;
                self.say(&ok);
            }
            "wedge" if ms < WATCHDOG_MS => {
                self.wedged = ms;
                self.owed = ok;
            }
            "wedge" => self.reset(Reset::Watchdog),
            "panic" => self.reset(Reset::Panic),
            _ => {
                let reply = self.sim.send(text).replace("board=sim", "board=pico");
                self.say(&reply);
            }
        }
    }

    fn reset(&mut self, cause: Reset) {
        self.sim.reset(cause);
        self.resets += 1;
        self.input.clear();
        self.output.clear();
    }

    /// Counts the steps since the last time, and times the ones the fixture is waiting for.
    fn count(&mut self) -> Vec<Step> {
        let steps = self.sim.board.steps.replace(vec![]).unwrap_or_default();
        for step in &steps {
            let forward = match self.swap(step.axis, Flaw::SwapsDirections) {
                axis if axis == step.axis => step.forward,
                other => self.sim.board.is_forward(other),
            };
            self.counts[step.axis] += if forward { 1 } else { -1 };
        }
        self.time(&steps);
        steps
    }

    fn time(&mut self, steps: &[Step]) {
        let Some((axis, count)) = self.record else {
            return;
        };
        let on_axis = steps.iter().filter(|step| step.axis == axis);
        self.periods.extend(on_axis.map(|step| step.at));
        if self.periods.len() >= count {
            self.record = None;
            self.fixture_output.extend(b"ok\n");
        }
    }

    /// Which axis's wire goes where `axis`'s should.
    fn swap(&self, axis: usize, flaw: Flaw) -> usize {
        if self.flaw == flaw && axis < 2 {
            1 - axis
        } else {
            axis
        }
    }

    /// Does what the fixture's firmware does.
    fn fixture(&mut self, line: &str) -> Option<String> {
        let line = Line::parse(line.as_bytes()).unwrap();
        let number = |key| line.number::<usize>(key).unwrap();
        let mut reply = "ok".to_owned();
        match line.verb {
            "hello" => reply += " board=hil",
            "open" => {
                let switch = self.swap(number("switch"), Flaw::SwapsSwitches);
                self.sim.board.hold(switch, true);
            }
            "close" => (0..6).for_each(|switch| self.sim.board.hold(switch, false)),
            "power" => self.sim.board.power(number("on") == 1),
            "heat" => {
                let status = if number("on") == 1 { Chip::TOO_HOT } else { 0 };
                self.sim.board.chip(number("axis")).status = status;
            }
            "count" => {
                for (axis, mut count) in self.counts.into_iter().enumerate() {
                    if self.flaw == Flaw::LosesSteps {
                        count -= count / 1_000;
                    }
                    reply += &format!(" c{axis}={count}");
                }
            }
            "pins" => {
                let bits = |is: &dyn Fn(usize) -> bool| {
                    (0..AXES).map(|axis| u8::from(is(axis)) << axis).sum::<u8>()
                };
                let enabled = bits(&|axis| {
                    let axis = self.swap(axis, Flaw::SwapsEnables);
                    self.sim.board.is_enabled(axis)
                });
                let forward = bits(&|axis| {
                    let axis = self.swap(axis, Flaw::SwapsDirections);
                    self.sim.board.is_forward(axis)
                });
                reply += &format!(" enabled={enabled} forward={forward}");
            }
            "record" => {
                self.record = Some((number("axis"), number("steps")));
                self.periods.clear();
                return None;
            }
            "periods" => {
                let pairs = self.periods.windows(2).skip(number("from") - 1).take(50);
                let times: Vec<_> = pairs.map(|pair| (pair[1] - pair[0]).to_string()).collect();
                reply += &format!(" t={}", times.join(","));
            }
            "trip" => {
                // USB takes a while to bring it, so the axes have been going.
                let before_us = 500 + number("delay_us") as u64;
                self.sim.board.run(before_us * CYCLES_PER_US);
                self.count();
                let opened = self.sim.board.now();
                if self.flaw == Flaw::StopsLate {
                    self.sim.board.run(50 * CYCLES_PER_US);
                }
                self.sim.board.hold(number("switch"), true);
                self.sim.board.run(100 * CYCLES_PER_US);
                let steps = self.count();
                for axis in 0..AXES {
                    let late: Vec<_> = steps.iter().filter(|step| step.axis == axis).collect();
                    let last = late.last().map_or(0, |step| step.at - opened);
                    let ns = last * 1_000 / CYCLES_PER_US;
                    reply += &format!(" n{axis}={} t{axis}={ns}", late.len());
                }
            }
            verb => panic!("the fixture has no {verb}"),
        }
        Some(reply)
    }
}

/// The host's end of the board's port.
struct BoardLink {
    bench: Arc<Mutex<Bench>>,
    resets: u32,
}

impl BoardLink {
    fn bench(&self) -> io::Result<MutexGuard<'_, Bench>> {
        let bench = self.bench.lock().unwrap();
        if bench.resets == self.resets {
            Ok(bench)
        } else {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
}

impl Link for BoardLink {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.bench()?.input.extend(bytes);
        Ok(())
    }

    fn receive(&mut self, to: &mut Vec<u8>) -> io::Result<()> {
        to.append(&mut self.bench()?.output);
        Ok(())
    }

    fn set_dtr(&mut self, on: bool) -> io::Result<()> {
        let mut bench = self.bench()?;
        if !on && bench.flaw != Flaw::IgnoresDtr {
            bench.sim.machine.host_closed();
        }
        Ok(())
    }
}

struct FixtureLink(Arc<Mutex<Bench>>);

impl Link for FixtureLink {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut bench = self.0.lock().unwrap();
        for line in str::from_utf8(bytes).unwrap().lines() {
            if let Some(reply) = bench.fixture(line) {
                bench.fixture_output.extend(format!("{reply}\n").bytes());
            }
        }
        Ok(())
    }

    fn receive(&mut self, to: &mut Vec<u8>) -> io::Result<()> {
        to.append(&mut self.0.lock().unwrap().fixture_output);
        Ok(())
    }

    fn set_dtr(&mut self, _: bool) -> io::Result<()> {
        Ok(())
    }
}

/// A rig on a simulated bench that runs in real time.
fn rig(flaw: Flaw) -> Rig {
    let bench = Arc::new(Mutex::new(Bench {
        sim: Sim::new(),
        flaw,
        resets: 0,
        lines: Lines::new(),
        input: vec![],
        output: vec![],
        counts: [0; AXES],
        wedged: 0,
        owed: String::new(),
        stalled: 0,
        record: None,
        periods: vec![],
        fixture_output: vec![],
    }));
    let running = Arc::downgrade(&bench);
    thread::spawn(move || {
        let mut next = Instant::now();
        while let Some(bench) = running.upgrade() {
            bench.lock().unwrap().run_ms();
            drop(bench);
            next += Duration::from_millis(1);
            thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    });
    let fixture = Port::new("fixture", Box::new(FixtureLink(bench.clone())));
    let open = move || {
        let link = BoardLink {
            resets: bench.lock().unwrap().resets,
            bench: bench.clone(),
        };
        Ok(Port::new("board", Box::new(link)))
    };
    Rig::new(open().unwrap(), fixture, Box::new(open)).unwrap()
}

#[test]
fn a_good_board_passes_every_check() {
    assert!(checks::run(&mut rig(Flaw::None), None).unwrap());
}

#[test]
fn a_good_board_stops_in_time() {
    assert!(stop::measure(&mut rig(Flaw::None), 6).unwrap());
}

#[test]
fn a_board_that_loses_steps_fails() {
    assert!(!checks::run(&mut rig(Flaw::LosesSteps), Some("homing")).unwrap());
}

#[test]
fn a_board_that_ignores_dtr_fails() {
    assert!(!checks::run(&mut rig(Flaw::IgnoresDtr), Some("closed port")).unwrap());
}

#[test]
fn a_board_that_stops_late_fails() {
    assert!(!stop::measure(&mut rig(Flaw::StopsLate), 6).unwrap());
}

#[test]
fn swapped_wires_fail() {
    assert!(checks::run(&mut rig(Flaw::None), Some("wiring")).unwrap());
    for flaw in [
        Flaw::SwapsSwitches,
        Flaw::SwapsEnables,
        Flaw::SwapsDirections,
    ] {
        assert!(!checks::run(&mut rig(flaw), Some("wiring")).unwrap());
    }
}
