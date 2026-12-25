// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Measures the stop: how many steps start after a switch opens, and when the last one does.

use std::time::Duration;

use crate::Result;
use crate::port::Port;

/// The most steps an axis may start after a trip.
const LIMIT_STEPS: u32 = 1;

/// Each axis's rate. The first is the fastest there is. The rest are just under it, so the four
/// are at different points in a step when the switch opens.
const RATES: [u32; 4] = [50_000, 49_500, 49_000, 48_500];

/// A move's steps: 2 s of them, so the trip always comes first.
const STEPS: u32 = 100_000;

/// The switches on the `pico` board, and whether the step program can watch each itself.
const SWITCHES: [(&str, bool); 6] = [
    ("x_stop", true),
    ("y_stop", true),
    ("z_stop", true),
    ("e0_stop", true),
    ("probe", false),
    ("th0", true),
];

const ALL_AXES: u8 = 0b1111;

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
pub fn measure(board: &mut Port, fixture: &mut Port, trials: u32) -> Result<bool> {
    fixture.ask("close")?;
    wait_until_stopped(board)?;
    board.ask("clear")?;
    for switch in 0..SWITCHES.len() {
        board.ask(&format!("arm switch={switch} axes=0"))?;
    }
    count_whole_moves(board, fixture)?;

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
            let (count, late) = trips(board, fixture, stop, load, trials)?;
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
    Ok(passed)
}

/// Waits out a move that a run cut short left going.
fn wait_until_stopped(board: &mut Port) -> Result<()> {
    for _ in 0..30 {
        if board.ask("report")?.get::<u8>("moving")? == 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("an axis has been moving for 3 s".into())
}

/// Checks the fixture's count against moves that finish, before trusting it with ones that don't.
fn count_whole_moves(board: &mut Port, fixture: &mut Port) -> Result<()> {
    for steps in [1, 257, 5_000] {
        let before = fixture.ask("count")?.axes::<u32>("c")?;
        board.ask(&format!("run axes={ALL_AXES} sps=50000 steps={steps}"))?;
        std::thread::sleep(Duration::from_millis(10 + u64::from(steps) / 50));
        let after = fixture.ask("count")?.axes::<u32>("c")?;
        let made: Vec<u32> = after
            .iter()
            .zip(before)
            .map(|(a, b)| a.wrapping_sub(b))
            .collect();
        if made.iter().any(|made| *made != steps) {
            return Err(format!("a move of {steps} made {made:?}: check the step wires").into());
        }
    }
    Ok(())
}

/// Trips every switch that can be stopped this way, and returns how many trips that was.
fn trips(
    board: &mut Port,
    fixture: &mut Port,
    stop: Stop,
    load: Load,
    trials: u32,
) -> Result<(u32, Late)> {
    let mut late = Late::default();
    let watch = u8::from(stop == Stop::Program);
    let switches: Vec<usize> = (0..SWITCHES.len())
        .filter(|i| stop == Stop::Interrupt || SWITCHES[*i].1)
        .collect();
    let each = trials.div_ceil(switches.len() as u32);
    for &switch in &switches {
        board.ask(&format!(
            "arm switch={switch} axes={ALL_AXES} watch={watch}"
        ))?;
        for trial in 0..each {
            // Spreads the trips over two of a step's 20 µs.
            let delay_us = trial * 7 % 41;
            let mut tries = 0;
            while !one_trip(board, fixture, load, switch, delay_us, &mut late)
                .map_err(|error| format!("{}, trip {trial}: {error}", SWITCHES[switch].0))?
            {
                tries += 1;
                if tries == TRIES {
                    return Err(format!("{TRIES} trips in a row missed the load").into());
                }
            }
        }
        board.ask(&format!("arm switch={switch} axes=0"))?;
    }
    Ok((each * switches.len() as u32, late))
}

/// Starts every axis, opens the switch, and checks the steps made against the ones reported.
/// `false` if the load was over before the switch opened, so the trip doesn't count.
fn one_trip(
    board: &mut Port,
    fixture: &mut Port,
    load: Load,
    switch: usize,
    delay_us: u32,
    late: &mut Late,
) -> Result<bool> {
    let from = board.ask("report")?.axes::<i32>("p")?;
    let counted = fixture.ask("count")?.axes::<u32>("c")?;
    for (axis, sps) in RATES.iter().enumerate() {
        board.ask(&format!("run axes={} sps={sps} steps={STEPS}", 1 << axis))?;
    }

    let mut commands = load.commands().into_iter();
    board.send(
        &load
            .commands()
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
    )?;
    if let Some(first) = commands.next() {
        board.reply(first)?;
    }
    let trip = fixture.ask(&format!("trip switch={switch} delay_us={delay_us}"))?;
    let busy = commands.len() == 0 || board.waiting()? < commands.len() * "ok\n".len();
    for command in commands {
        board.reply(command)?;
    }

    // The feed settles the axes within a millisecond.
    std::thread::sleep(Duration::from_millis(2));
    let report = board.ask("report")?;
    for (key, expected) in [
        ("moving", 0),
        ("dry", 0),
        ("tripped", 1 << switch),
        ("halted", ALL_AXES),
    ] {
        let value: u8 = report.get(key)?;
        if value != expected {
            return Err(format!("{key} is {value} after the trip, not {expected}").into());
        }
    }
    let to = report.axes::<i32>("p")?;
    let now = fixture.ask("count")?.axes::<u32>("c")?;
    for axis in 0..4 {
        let reported = to[axis].wrapping_sub(from[axis]) as u32;
        let made = now[axis].wrapping_sub(counted[axis]);
        if reported != made {
            return Err(format!("axis {axis} reports {reported} steps and made {made}").into());
        }
        if made == 0 || made >= STEPS {
            return Err(format!("axis {axis} wasn't moving when the switch opened").into());
        }
    }
    if busy {
        let steps = trip.axes::<u32>("n")?;
        late.axes += steps.iter().filter(|steps| **steps > 0).count() as u32;
        late.steps = steps.into_iter().fold(late.steps, u32::max);
        late.ns = trip.axes::<u32>("t")?.into_iter().fold(late.ns, u32::max);
    }

    fixture.ask("close")?;
    board.ask("clear")?;
    Ok(busy)
}
