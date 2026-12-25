// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The spec's rules, held to whatever a host and a machine do to it.
//!
//! Each test does random things to the simulated board, and checks every step it made. The
//! checks go by the board's own record and what the host has been told, so an axis that's wrongly
//! left homed is caught the next time it moves.

mod common;

use common::*;
use heimdahl_core::config::Direction;
use heimdahl_core::machine::{Role, State};
use heimdahl_core::step::CLOCK_HZ;
use heimdahl_core::tmc2209::Chip;
use heimdahl_sim::{AXES, Step};
use proptest::prelude::*;

/// What the inputs guard: a limit at the low end of axes 0 to 2, and axis 2's probe and then its
/// guard at the high end. Axis 3 has none.
const ROLES: [Option<Role>; 6] = [
    Some(Role::Limit(0, Direction::Minus)),
    Some(Role::Limit(1, Direction::Minus)),
    Some(Role::Limit(2, Direction::Minus)),
    Some(Role::Probe(2, Direction::Plus)),
    Some(Role::Limit(2, Direction::Plus)),
    Some(Role::Estop),
];

#[derive(Clone, Debug)]
enum Act {
    /// A command.
    Send(String),
    /// Opens an input or lets it go.
    Hold(usize, bool),
    /// Opens an input and lets it go, too fast to be a press.
    Blip(usize),
    /// Runs for a time, with a host or without.
    Run(u32),
    Silence(u32),
    Hangup,
    Power(bool),
    Hot(usize, bool),
}

fn any_command() -> impl Strategy<Value = String> {
    let axis = 0..AXES;
    let which = prop_oneof![
        Just("all".to_string()),
        (0..AXES).prop_map(|n| n.to_string())
    ];
    let speed = prop_oneof![
        Just(String::new()),
        (4u32..25_000).prop_map(|n| format!(" sps={n}"))
    ];
    let accel = prop_oneof![
        2 => Just(String::new()),
        1 => (1u32..110_000).prop_map(|n| format!(" accel={n}"))
    ];
    prop_oneof![
        6 => (axis.clone(), -500i32..11_000, speed.clone(), accel.clone())
            .prop_map(|(axis, to, sps, accel)| format!("move {axis} to={to}{sps}{accel}")),
        6 => (axis.clone(), -450i32..450, speed, accel)
            .prop_map(|(axis, by, sps, accel)| format!("move {axis} by={by}{sps}{accel}")),
        2 => (0i32..11_000, 4u32..1_100).prop_map(|(to, sps)| format!("probe 2 to={to} sps={sps}")),
        3 => axis.clone().prop_map(|axis| format!("home {axis}")),
        2 => (which.clone(), prop_oneof![Just("stop"), Just("halt")])
            .prop_map(|(which, verb)| format!("{verb} {which}")),
        4 => which.prop_map(|which| format!("clear {which}")),
        3 => axis.clone().prop_map(|axis| format!("enable {axis}")),
        1 => axis.clone().prop_map(|axis| format!("disable {axis}")),
        1 => (axis, prop_oneof![
            Just("current=500"), Just("reverse=1"), Just("microsteps=8"), Just("home_sps=2000"),
        ]).prop_map(|(axis, set)| format!("config {axis} {set}")),
        1 => Just("status".to_string()),
    ]
}

fn any_act() -> impl Strategy<Value = Act> {
    prop_oneof![
        12 => any_command().prop_map(Act::Send),
        3 => (0usize..6, any::<bool>()).prop_map(|(input, open)| Act::Hold(input, open)),
        2 => (0usize..6).prop_map(Act::Blip),
        10 => (1u32..400).prop_map(Act::Run),
        1 => (900u32..1_500).prop_map(Act::Silence),
        1 => Just(Act::Hangup),
        1 => any::<bool>().prop_map(Act::Power),
        1 => (0..AXES, any::<bool>()).prop_map(|(axis, hot)| Act::Hot(axis, hot)),
    ]
}

/// A move the machine accepted.
#[derive(Clone, Copy, Debug)]
struct Accepted {
    number: u16,
    /// The shortest time between its steps, in cycles.
    gap: u64,
    /// The most steps it can make.
    most: u32,
    made: u32,
    /// The longest it can take to stop, in milliseconds.
    stop_ms: u64,
    /// It was accepted since the last check, so it can have started after a fault.
    fresh: bool,
    homing: bool,
    /// Its home switch was pressed by hand or its motor had no power, so where it homes to is
    /// anyone's guess.
    misled: bool,
}

/// The least time between steps at a speed, in cycles, to within the rounding.
fn period(sps: u32) -> u64 {
    u64::from(CLOCK_HZ / sps) - 2
}

struct Checker {
    bench: Bench,
    moves: [Option<Accepted>; AXES],
    /// The steps made less the position reported, for each axis.
    offset: [i64; AXES],
    made: [i64; AXES],
    /// The last step, and the move it was in.
    last: [Option<(Step, u16)>; AXES],
    reversed: [bool; AXES],
    /// When the host last sent a command, in milliseconds.
    heard: u64,
    /// The inputs held open by hand.
    held: u8,
    /// Whether the host can think an axis is homed, and whether it knows of a fault on it.
    homed: [bool; AXES],
    faulted: [bool; AXES],
    unpowered: bool,
    /// When every axis moving at a fault has to have stopped, in milliseconds.
    stop_by: [Option<u64>; AXES],
}

/// The longest ramp from the top speed, the 5 ms already queued, and the rest after a halt.
const STOP_MS: u64 = ((TOP - START) * 1_000 / ACCEL) as u64 + 30;

/// The host watchdog's time until it's set.
const WATCHDOG_MS: u64 = 1_000;

impl Checker {
    fn new(mut bench: Bench) -> Self {
        bench.events.clear();
        bench.sim.board.steps = Some(vec![]);
        let offset = std::array::from_fn(|axis| -i64::from(bench.position(axis)));
        Self {
            bench,
            moves: [None; AXES],
            offset,
            made: [0; AXES],
            last: [None; AXES],
            reversed: [false; AXES],
            heard: 0,
            held: 0,
            homed: [true, true, true, false],
            faulted: [false; AXES],
            unpowered: false,
            stop_by: [None; AXES],
        }
    }

    fn act(&mut self, act: &Act) {
        match act {
            Act::Send(line) => self.send(line),
            Act::Hold(input, open) => {
                self.bench.sim.board.hold(*input, *open);
                self.held = self.held & !(1 << input) | u8::from(*open) << input;
            }
            Act::Blip(input) => {
                self.bench.sim.board.hold(*input, true);
                self.bench.sim.board.hold(*input, false);
                self.held &= !(1 << input);
            }
            Act::Run(ms) => {
                for _ in 0..*ms {
                    self.bench.run(1);
                    self.heard = self.bench.sim.board.ms();
                    self.check();
                }
            }
            Act::Silence(ms) => {
                for _ in 0..*ms {
                    self.bench.run_silent(1);
                    self.check();
                }
            }
            Act::Hangup => {
                self.bench.sim.machine.host_closed();
                self.bench.collect();
            }
            Act::Power(on) => {
                self.bench.sim.board.power(*on);
                self.unpowered = !on;
            }
            Act::Hot(axis, hot) => {
                self.bench.sim.board.chip(*axis).status = if *hot { Chip::TOO_HOT } else { 0 };
            }
        }
        self.check();
    }

    fn send(&mut self, line: &str) {
        let mut words = line.split(' ');
        let verb = words.next().unwrap();
        let axis: usize = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let faulted = self.faulted.contains(&true);
        let creeping = !self.homed[axis] || faulted;
        let (number, reply) = self.bench.send(line);
        self.heard = self.bench.sim.board.ms();
        if verb == "clear" {
            // It drops what it can, whatever it answers.
            let (_, status) = self.bench.send("status");
            let faults = status.split_once("faults=").unwrap().1;
            let faults = faults.split([',', ' ']).take(AXES);
            for (faulted, faults) in self.faulted.iter_mut().zip(faults) {
                *faulted &= faults != "-";
            }
        }
        if reply != "ok" {
            assert!(
                reply.starts_with("err ") || reply.starts_with("ok state="),
                "{reply}"
            );
            return;
        }
        match verb {
            "disable" | "home" => self.homed[axis] = false,
            _ => {}
        }
        if line.ends_with("reverse=1") {
            self.reversed[axis] = true;
        }
        assert!(
            !faulted || !matches!(verb, "home" | "probe"),
            "{line} with a fault"
        );
        let (gap, most) = match verb {
            "move" if creeping => (period(START), UNHOMED_MAX),
            "move" => (period(TOP), 20_000),
            "probe" => (period(START), PROBE_MAX),
            "home" => (period(8_000), u32::MAX),
            _ => return,
        };
        // A slow step takes a while by itself, and one more can be queued.
        let sps = line.split_once("sps=").map_or(START, |(_, sps)| {
            sps.split(' ').next().unwrap().parse().unwrap()
        });
        let sps = u64::from(sps);
        assert!(self.moves[axis].is_none(), "{line} while another is going");
        self.moves[axis] = Some(Accepted {
            number,
            gap,
            most,
            made: 0,
            stop_ms: STOP_MS + 2 * 1_000 / sps,
            fresh: true,
            homing: verb == "home",
            misled: self.held >> axis & 1 != 0 || self.unpowered,
        });
    }

    fn check(&mut self) {
        self.check_steps();
        let now = self.bench.sim.board.ms();
        for event in std::mem::take(&mut self.bench.events) {
            let words: Vec<_> = event.split(' ').collect();
            let after = |key: &str| words.iter().find_map(|word| word.strip_prefix(key));
            match words[1] {
                "fault" => {
                    let axis: usize = after("axis=").unwrap().parse().unwrap();
                    assert_ne!(after("faults="), Some("-"));
                    self.faulted[axis] = true;
                    self.homed[axis] &= after("faults=") == Some("host_lost");
                    for other in 0..AXES {
                        if let Some(on) = self.moves[other].filter(|on| !on.fresh) {
                            self.stop_by[other].get_or_insert(now + on.stop_ms);
                        }
                    }
                    if !after("faults=").unwrap().contains("host_lost") {
                        assert!(!self.bench.is_moving(axis) && !self.bench.is_homed(axis));
                    }
                }
                "end" => {
                    let axis: usize = after("axis=").unwrap().parse().unwrap();
                    let ended = self.moves[axis].take().expect("an end with no move");
                    assert_eq!(words[2], ended.number.to_string());
                    let position: i64 = after("pos=").unwrap().parse().unwrap();
                    if ended.homing && after("result=") == Some("done") {
                        assert_eq!(position, 0);
                        self.homed[axis] = true;
                        // The backoff from where the switch really is.
                        let place = self.bench.sim.board.place(axis);
                        assert!(ended.misled || place == -1_800, "home is at {place}");
                        self.offset[axis] = self.made[axis] - position;
                    }
                    assert_eq!(position, self.made[axis] - self.offset[axis], "{event}");
                    self.stop_by[axis] = None;
                }
                other => panic!("{other}"),
            }
        }
        for axis in 0..AXES {
            // An end can wait for the axis to rest.
            assert!(self.moves[axis].is_some() || !self.bench.is_moving(axis));
            assert!(
                self.stop_by[axis].is_none_or(|by| now <= by),
                "{axis} didn't stop"
            );
            if let Some(on) = &mut self.moves[axis] {
                on.fresh = false;
                on.misled |= self.held >> axis & 1 != 0 || self.unpowered;
                let quiet = now > self.heard + WATCHDOG_MS + on.stop_ms;
                assert!(
                    !quiet || !self.bench.is_moving(axis),
                    "it moves with no host"
                );
            }
            if self.bench.state(axis) == State::Disabled {
                assert!(!self.bench.sim.board.is_enabled(axis) && !self.bench.is_homed(axis));
            }
        }
    }

    /// Checks every step since the last time.
    fn check_steps(&mut self) {
        for step in self.bench.sim.board.steps.replace(vec![]).unwrap() {
            let axis = step.axis;
            assert!(step.enabled, "a step with the driver off");
            let forward = step.forward != self.reversed[axis];
            self.made[axis] += if forward { 1 } else { -1 };
            let going = if forward {
                Direction::Plus
            } else {
                Direction::Minus
            };
            for (input, role) in ROLES.iter().enumerate() {
                let guards = match role {
                    Some(Role::Limit(on, end) | Role::Probe(on, end)) => {
                        *on == axis && *end == going
                    }
                    Some(Role::Estop) => true,
                    None => false,
                };
                assert!(
                    !guards || step.open >> input & 1 == 0,
                    "a step into input {input}"
                );
            }
            let on = self.moves[axis].as_mut().expect("a step with no move");
            on.made += 1;
            assert!(on.made <= on.most, "{on:?} went too far");
            if let Some((last, number)) = self.last[axis] {
                // A new move, or a new leg of homing, starts from rest.
                let fresh = number != on.number || last.forward != step.forward;
                let least = if fresh {
                    on.gap.max(period(START))
                } else {
                    on.gap
                };
                let gap = step.at - last.at;
                assert!(gap >= least, "{on:?} went too fast: {gap}");
            }
            self.last[axis] = Some((step, on.number));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

    #[test]
    fn keeps_its_rules_whatever_happens(acts in proptest::collection::vec(any_act(), 1..60)) {
        let mut checker = Checker::new(Bench::homed());
        for act in &acts {
            checker.act(act);
        }
    }

    #[test]
    fn answers_anything_in_any_state(
        lines in proptest::collection::vec(
            prop_oneof![any_command(), "[ -~]{0,40}", "(config|input|move) [0-9a-z_=+ -]{0,40}"],
            1..80,
        ),
    ) {
        let mut bench = Bench::enabled();
        for line in lines {
            let reply = bench.sim.send(&format!("7 {line}"));
            let known = ["7 ok", "7 err ", "0 err bad_line"];
            prop_assert!(known.iter().any(|start| reply.starts_with(start)), "{}", reply);
            bench.run_silent(3);
        }
    }
}
