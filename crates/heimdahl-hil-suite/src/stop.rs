// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Measures the stop: how many steps start after a switch opens, and when the last one does.

use crate::Result;
use crate::rig::{AXES, INPUTS, Rig, Speeds};

/// The most steps an axis may start after a trip.
const LIMIT_STEPS: u32 = 1;

/// Each axis's rate. The first is the fastest there is. The rest are just under it, so the four
/// are at different points in a step when the switch opens.
const RATES: [u32; AXES] = [50_000, 49_500, 49_000, 48_500];

/// A move's steps: 2 s of them, so the trip always comes first.
const STEPS: i32 = 100_000;

/// The input the step program can't watch, since it trips low.
const LOW: &str = "probe";

/// How many times to try for a trip that lands while the board is busy.
const TRIES: u32 = 20;

/// What the board is doing when the switch opens.
#[derive(Clone, Copy)]
enum Load {
    Idle,
    /// Reading and answering a stream of commands, which masks interrupts often.
    Usb,
    /// Stuck in a task that never yields.
    Stuck,
}

impl Load {
    /// The commands that make the load. The first one's reply says it has started.
    fn commands(self) -> Vec<&'static str> {
        match self {
            Self::Idle => vec![],
            Self::Usb => vec!["ping"; 300],
            Self::Stuck => vec!["ping", "wedge ms=10"],
        }
    }
}

/// What stops the steps.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Interrupt,
    /// The step program's own check of the pin, with the interrupt behind it.
    Program,
}

impl Stop {
    /// The latest a step may start after a trip. The interrupt's is the spec's. The program's is
    /// far under what the interrupt can do, so it shows the program stopped the axis.
    fn limit_ns(self) -> u32 {
        match self {
            Self::Interrupt => 20_000,
            Self::Program => 200,
        }
    }
}

/// The steps that started after a set of trips.
#[derive(Default)]
struct Late {
    /// How many times an axis started one.
    axes: u32,
    /// The most one axis started.
    steps: u32,
    /// The latest one started.
    ns: u32,
}

/// Runs every load and way of stopping, prints them, and says whether all were in the limits.
pub fn measure(rig: &mut Rig, trials: u32) -> Result<bool> {
    rig.fresh()?;
    for (axis, sps) in RATES.into_iter().enumerate() {
        let speeds = Speeds {
            start: sps,
            top: sps,
            accel: 1_000_000,
        };
        rig.configure(axis, speeds)?;
    }

    println!("At least {trials} trips a row, 4 axes each.\n");
    println!(
        "| Stopped by | Load | Trips | Late steps | Most on an axis | Latest, µs | Limit, µs | |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut passed = true;
    for (stop, stop_name) in [
        (Stop::Interrupt, "interrupt"),
        (Stop::Program, "step program"),
    ] {
        for (load, load_name) in [
            (Load::Idle, "idle"),
            (Load::Usb, "USB flood"),
            (Load::Stuck, "stuck task"),
        ] {
            let (count, late) = trips(rig, stop, load, trials)?;
            let passes = late.ns <= stop.limit_ns() && late.steps <= LIMIT_STEPS;
            passed &= passes;
            println!(
                "| {stop_name} | {load_name} | {count} | {} | {} | {:.2} | {:.1} | {} |",
                late.axes,
                late.steps,
                f64::from(late.ns) / 1_000.0,
                f64::from(stop.limit_ns()) / 1_000.0,
                if passes { "pass" } else { "FAIL" },
            );
        }
    }
    rig.fresh()?;
    Ok(passed)
}

/// Trips every switch that can be stopped this way, and returns how many trips that was.
fn trips(rig: &mut Rig, stop: Stop, load: Load, trials: u32) -> Result<(u32, Late)> {
    let mut late = Late::default();
    let watch = u8::from(stop == Stop::Program);
    let switches: Vec<usize> = (0..INPUTS.len())
        .filter(|index| stop == Stop::Interrupt || INPUTS[*index] != LOW)
        .collect();
    let each = trials.div_ceil(switches.len() as u32);
    rig.board.ask(&format!("watch on={watch}"))?;
    for &switch in &switches {
        let name = INPUTS[switch];
        // An estop is the one job that stops every axis.
        rig.board.ask(&format!("input {name} role=estop"))?;
        for trial in 0..each {
            // Spreads the trips over two of a step's 20 µs.
            let delay_us = trial * 7 % 41;
            let mut tries = 0;
            while !one_trip(rig, load, switch, delay_us, &mut late)
                .map_err(|error| format!("{name}, trip {trial}: {error}"))?
            {
                tries += 1;
                if tries == TRIES {
                    return Err(format!("{TRIES} trips in a row missed the load").into());
                }
            }
        }
        rig.board.ask(&format!("input {name} role=none"))?;
    }
    Ok((each * switches.len() as u32, late))
}

/// Starts every axis, opens the switch, and checks the steps made against the ones reported.
/// `false` if the load was over before the switch opened, so the trip doesn't count.
fn one_trip(
    rig: &mut Rig,
    load: Load,
    switch: usize,
    delay_us: u32,
    late: &mut Late,
) -> Result<bool> {
    rig.enable()?;
    let from = rig.counts()?;
    let mut moves = vec![];
    for axis in 0..AXES {
        moves.push(rig.board.begin(&format!("move {axis} by={STEPS}"))?);
    }

    let mut numbers = vec![];
    for command in load.commands() {
        numbers.push(rig.board.send(command)?);
    }
    if let Some(first) = numbers.first() {
        rig.board
            .reply(*first)?
            .map_err(|why| format!("the load got {why}"))?;
    }
    let trip = rig
        .fixture
        .ask(&format!("trip switch={switch} delay_us={delay_us}"))?;
    let busy = match numbers.last() {
        Some(last) => {
            let over = rig.board.has_replied(*last)?;
            if !over {
                rig.board
                    .reply(*last)?
                    .map_err(|why| format!("the load got {why}"))?;
            }
            !over
        }
        None => true,
    };

    for number in moves {
        rig.board.ended(number, "fault")?;
    }
    rig.enabled(0)?;
    rig.agree()?;
    for (axis, (to, from)) in rig.counts()?.into_iter().zip(from).enumerate() {
        let made = to.wrapping_sub(from);
        if !(1..STEPS).contains(&made) {
            return Err(format!("axis {axis} wasn't moving when the switch opened").into());
        }
    }
    if busy {
        let steps = trip.axes::<u32>("n")?;
        late.axes += steps.iter().filter(|steps| **steps > 0).count() as u32;
        late.steps = steps.into_iter().fold(late.steps, u32::max);
        late.ns = trip.axes::<u32>("t")?.into_iter().fold(late.ns, u32::max);
    }

    rig.fixture.ask("close")?;
    rig.board.forget_events();
    rig.clear()?;
    Ok(busy)
}
