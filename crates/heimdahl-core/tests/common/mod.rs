// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A configured machine on a simulated board, for the tests.

#![allow(dead_code, reason = "each test file uses its own part")]

use heimdahl_core::config::Direction;
use heimdahl_core::machine::State;
use heimdahl_sim::sim::Sim;
use heimdahl_sim::{AXES, Switch};

pub const X_STOP: usize = 0;
pub const Z_STOP: usize = 2;
pub const E0_STOP: usize = 3;
pub const PROBE: usize = 4;
pub const TH0: usize = 5;

/// Settings every axis shares.
pub const START: u32 = 1_000;
pub const TOP: u32 = 20_000;
pub const ACCEL: u32 = 100_000;
pub const UNHOMED_MAX: u32 = 400;
pub const PROBE_MAX: u32 = 1_500;

/// How long an axis rests after it's stopped short.
pub const REST_MS: u32 = 20;

pub struct Bench {
    pub sim: Sim,
    number: u16,
    pub events: Vec<String>,
}

impl Bench {
    /// Just turned on, with switches where the axes press them.
    pub fn new() -> Self {
        let mut sim = Sim::new();
        let ends = [
            (0, 0, Direction::Minus, -2_000),
            (1, 1, Direction::Minus, -2_000),
            (2, 2, Direction::Minus, -2_000),
            (E0_STOP, 2, Direction::Plus, 5_000),
            (PROBE, 2, Direction::Plus, 5_600),
        ];
        for (input, axis, end, at) in ends {
            sim.board.place_switch(Switch {
                input,
                axis,
                end,
                at,
            });
        }
        Self {
            sim,
            number: 0,
            events: vec![],
        }
    }

    /// Configured, with every driver ready.
    pub fn configured() -> Self {
        let mut bench = Self::new();
        for axis in 0..AXES {
            bench.ok(&format!(
                "config {axis} current=800 microsteps=16 start={START} top={TOP} accel={ACCEL}"
            ));
            bench.ok(&format!(
                "config {axis} min=0 max=10000 unhomed_max={UNHOMED_MAX} probe_max={PROBE_MAX}"
            ));
            bench.ok(&format!(
                "config {axis} home_dir=- home_sps=8000 home_travel=6000 home_backoff=200 \
                 home_pos=0"
            ));
        }
        for line in [
            "input x_stop role=limit axis=0 dir=-",
            "input y_stop role=limit axis=1 dir=-",
            "input z_stop role=limit axis=2 dir=-",
            "input e0_stop role=probe axis=2 dir=+",
            "input probe role=limit axis=2 dir=+",
            "input th0 role=estop",
        ] {
            bench.ok(line);
        }
        bench.run(100);
        bench
    }

    /// Configured, with every driver on.
    pub fn enabled() -> Self {
        let mut bench = Self::configured();
        for axis in 0..AXES {
            bench.ok(&format!("enable {axis}"));
        }
        bench
    }

    /// Enabled, with axes 0 to 2 homed.
    pub fn homed() -> Self {
        let mut bench = Self::enabled();
        for axis in 0..3 {
            let number = bench.ok(&format!("home {axis}"));
            bench.wait();
            bench.ended(number, axis, "done", 0);
        }
        bench
    }

    /// Sends a command and returns its number and the rest of the reply.
    pub fn send(&mut self, line: &str) -> (u16, String) {
        self.number += 1;
        let number = self.number;
        let reply = self.sim.send(&format!("{number} {line}"));
        let rest = reply.strip_prefix(&format!("{number} "));
        let rest = rest.unwrap_or_else(|| panic!("{line}: {reply}")).into();
        self.collect();
        (number, rest)
    }

    #[track_caller]
    pub fn ok(&mut self, line: &str) -> u16 {
        let (number, reply) = self.send(line);
        assert_eq!(reply, "ok", "{line}");
        number
    }

    #[track_caller]
    pub fn refused(&mut self, line: &str, error: &str) {
        assert_eq!(self.send(line).1, format!("err {error}"), "{line}");
    }

    /// Takes every event that's ready.
    pub fn collect(&mut self) {
        while let Some(event) = self.sim.event() {
            self.events.push(event);
        }
    }

    /// Runs with no host.
    pub fn run_silent(&mut self, ms: u32) {
        for _ in 0..ms {
            self.sim.run_ms();
            self.collect();
        }
    }

    /// Runs with a host that keeps the watchdog fed.
    pub fn run(&mut self, ms: u32) {
        for ms in 0..ms {
            if ms % 500 == 0 {
                self.ok("ping");
            }
            self.run_silent(1);
        }
    }

    /// Runs until nothing moves and every end is in.
    #[track_caller]
    pub fn wait(&mut self) {
        for _ in 0..60_000 {
            if (0..AXES).all(|axis| !self.is_busy(axis)) {
                self.run(REST_MS);
                return;
            }
            self.run(1);
        }
        panic!("still moving after a minute: {}", self.send("status").1);
    }

    /// Whether its step generator is going.
    pub fn is_moving(&self, axis: usize) -> bool {
        self.sim.board.is_running(axis)
    }

    /// Whether it's in a move, or resting between two legs of homing.
    pub fn is_busy(&self, axis: usize) -> bool {
        !matches!(
            self.state(axis),
            State::Disabled | State::Idle | State::Fault
        )
    }

    pub fn state(&self, axis: usize) -> State {
        self.sim.machine.axis(axis, &self.sim.board).unwrap().state
    }

    pub fn position(&self, axis: usize) -> i32 {
        let status = self.sim.machine.axis(axis, &self.sim.board);
        status.unwrap().position
    }

    pub fn is_homed(&self, axis: usize) -> bool {
        self.sim.machine.axis(axis, &self.sim.board).unwrap().homed
    }

    /// Checks for a move's one `end`, and takes it.
    #[track_caller]
    pub fn ended(&mut self, number: u16, axis: usize, result: &str, position: i32) {
        self.saw(&format!(
            "! end {number} axis={axis} result={result} pos={position}"
        ));
    }

    /// Checks for an event, and takes it.
    #[track_caller]
    pub fn saw(&mut self, event: &str) {
        let at = self.events.iter().position(|seen| seen == event);
        let at = at.unwrap_or_else(|| panic!("no {event:?} in {:?}", self.events));
        self.events.remove(at);
    }
}
