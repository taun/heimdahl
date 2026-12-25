// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! `heimdahl-sim`: heimdahl on a pseudo-terminal, in real time.
//!
//! It prints the terminal's path, then takes the protocol there as the firmware does over USB.
//! What a person would do to the machine is a line on standard input:
//!
//! - `open <input>` and `close <input>`, to press a switch by hand and let it go
//! - `switch <input> axis=<n> above=<steps>`, or `below=`, to put one where an axis presses it,
//!   in steps from where the axis was when the simulator started
//! - `power off` and `power on`, for the motor supply
//! - `overheat <axis>` and `cool <axis>`, for a driver
//! - `hangup`, as if the host had closed the port, since the simulator can't tell
//! - `reset`, as if the microcontroller's watchdog had fired. The terminal stays
//!
//! Each gets `ok` or `err` on standard output. It ends when standard input does, or when it's sent
//! `bootloader`, which takes the terminal away as the firmware's port goes away.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::os::fd::OwnedFd;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use heimdahl_core::config::Direction;
use heimdahl_core::line::Lines;
use heimdahl_core::machine::Reset;
use heimdahl_core::tmc2209::Chip;
use heimdahl_sim::sim::Sim;
use heimdahl_sim::{AXES, PROFILE, Switch};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::pty::OpenptFlags;
use rustix::termios::OptionalActions;

const TICK: Duration = Duration::from_millis(1);

/// How far behind it can get and still catch up, as when the computer sleeps.
const LATE: Duration = Duration::from_millis(100);

/// How long a host has to read the last reply.
const LINGER: Duration = Duration::from_millis(200);

fn main() -> io::Result<()> {
    let (mut port, path) = Port::open()?;
    println!("{path}");

    let (sender, controls) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
    });

    let mut sim = Sim::new();
    let mut next = Instant::now();
    loop {
        match controls.try_recv() {
            Ok(line) => {
                let done = control(&mut sim, &line).is_some();
                println!("{}", if done { "ok" } else { "err" });
                io::stdout().flush()?;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Ok(()),
        }
        sim.run_ms();
        if port.serve(&mut sim)? && sim.machine.is_leaving() {
            // Closing the terminal loses what the host hasn't read.
            thread::sleep(LINGER);
            return Ok(());
        }

        next += TICK;
        let now = Instant::now();
        if now > next + LATE {
            next = now;
        }
        thread::sleep(next.saturating_duration_since(now));
    }
}

/// Does what a line of standard input asks, or returns `None` if it can't be read.
fn control(sim: &mut Sim, line: &str) -> Option<()> {
    let input = |name: &str| PROFILE.inputs.iter().position(|input| *input == name);
    let axis = |text: &str| text.parse().ok().filter(|axis| *axis < AXES);
    let words: Vec<_> = line.split_whitespace().collect();
    match words[..] {
        ["open", name] => sim.board.hold(input(name)?, true),
        ["close", name] => sim.board.hold(input(name)?, false),
        ["switch", name, on, at] => {
            let (end, at) = match at.split_once('=')? {
                ("above", at) => (Direction::Plus, at),
                ("below", at) => (Direction::Minus, at),
                _ => return None,
            };
            sim.board.place_switch(Switch {
                input: input(name)?,
                axis: axis(on.strip_prefix("axis=")?)?,
                end,
                at: at.parse().ok()?,
            });
        }
        ["power", "on"] => sim.board.power(true),
        ["power", "off"] => sim.board.power(false),
        ["overheat", on] => sim.board.chip(axis(on)?).status = Chip::TOO_HOT,
        ["cool", on] => sim.board.chip(axis(on)?).status = 0,
        ["hangup"] => sim.machine.host_closed(),
        ["reset"] => sim.reset(Reset::Watchdog),
        _ => return None,
    }
    Some(())
}

/// The heimdahl end of the pseudo-terminal.
struct Port {
    terminal: OwnedFd,
    /// The host's end, held so the terminal outlives a host that closes it.
    _host: OwnedFd,
    lines: Lines,
    input: VecDeque<u8>,
    /// What the terminal hasn't had room for.
    output: Vec<u8>,
}

impl Port {
    /// Opens a terminal, and returns the path of the host's end too.
    fn open() -> io::Result<(Self, String)> {
        let terminal = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        rustix::pty::grantpt(&terminal)?;
        rustix::pty::unlockpt(&terminal)?;
        let path = rustix::pty::ptsname(&terminal, Vec::new())?;
        let path = path.into_string().map_err(io::Error::other)?;

        let host = rustix::fs::open(&path, OFlags::RDWR | OFlags::NOCTTY, Mode::empty())?;
        let mut settings = rustix::termios::tcgetattr(&host)?;
        settings.make_raw();
        rustix::termios::tcsetattr(&host, OptionalActions::Now, &settings)?;

        let flags = rustix::fs::fcntl_getfl(&terminal)?;
        rustix::fs::fcntl_setfl(&terminal, flags | OFlags::NONBLOCK)?;
        let port = Self {
            terminal,
            _host: host,
            lines: Lines::new(),
            input: VecDeque::new(),
            output: Vec::new(),
        };
        Ok((port, path))
    }

    /// Answers every line that's come in and sends every event, and returns whether it's all gone
    /// out. It stops while the terminal is full, so a host that doesn't read isn't answered.
    fn serve(&mut self, sim: &mut Sim) -> io::Result<bool> {
        let mut bytes = [0; 256];
        if self.input.is_empty() {
            match rustix::io::read(&self.terminal, &mut bytes) {
                Ok(count) => self.input.extend(&bytes[..count]),
                Err(Errno::AGAIN | Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        loop {
            if !self.flush()? {
                return Ok(false);
            }
            if let Some(event) = sim.event() {
                self.say(&event);
                continue;
            }
            let Some(byte) = self.input.pop_front() else {
                return Ok(true);
            };
            if let Some(line) = self.lines.push(byte) {
                // One that's too long gets the same answer as an empty one.
                let reply = sim
                    .machine
                    .command(line.unwrap_or_default(), &mut sim.board);
                self.say(&reply);
            }
        }
    }

    fn say(&mut self, line: &str) {
        self.output.extend(line.as_bytes());
        self.output.push(b'\n');
    }

    /// Writes what it can, and returns whether that was all of it.
    fn flush(&mut self) -> io::Result<bool> {
        while !self.output.is_empty() {
            match rustix::io::write(&self.terminal, &self.output) {
                Ok(count) => drop(self.output.drain(..count)),
                Err(Errno::AGAIN) => return Ok(false),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(true)
    }
}
