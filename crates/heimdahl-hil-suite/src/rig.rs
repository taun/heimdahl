// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The two boards together: heimdahl's protocol on one, and the fixture's view of its pins.

use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

use crate::Result;
use crate::port::{Port, Values};

pub const AXES: usize = 4;

/// The board's inputs, in the fixture's order.
pub const INPUTS: [&str; 6] = ["x_stop", "y_stop", "z_stop", "e0_stop", "probe", "th0"];

/// How long to wait for a reply, or for something that should happen soon.
pub const SOON: Duration = Duration::from_secs(2);

/// How often to say something, so the board's host watchdog doesn't fire.
const PING: Duration = Duration::from_millis(200);

/// How long the board can take to reset and show up on USB again.
const RESET: Duration = Duration::from_secs(15);

/// The board, by heimdahl's protocol.
pub struct Board {
    port: Port,
    number: u16,
    /// Events that nothing has asked for yet.
    events: VecDeque<Values>,
}

impl Board {
    pub fn new(port: Port) -> Self {
        Self {
            port,
            number: 0,
            events: VecDeque::new(),
        }
    }

    /// Sends a command without waiting for its reply, and returns its number.
    pub fn send(&mut self, command: &str) -> Result<u16> {
        self.number = self.number % u16::MAX + 1;
        self.port.send(&format!("{} {command}\n", self.number))?;
        Ok(self.number)
    }

    /// Waits for the reply to a number, and returns it, or its error's name.
    pub fn reply(&mut self, number: u16) -> Result<std::result::Result<Values, String>> {
        let end = Instant::now() + SOON;
        while let Some(line) = self
            .port
            .line(end.saturating_duration_since(Instant::now()))?
        {
            if let Some(reply) = self.sort(&line, number) {
                return Ok(match reply.strip_prefix("err ") {
                    Some(error) => Err(error.into()),
                    None => Ok(Values(reply.into())),
                });
            }
        }
        Err(format!("the board didn't reply to {number}").into())
    }

    /// Whether the reply to a number has come. It takes the reply.
    pub fn has_replied(&mut self, number: u16) -> Result<bool> {
        while let Some(line) = self.port.line(Duration::ZERO)? {
            if self.sort(&line, number).is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Keeps an event, and returns the rest of the line if it's the reply to `number`.
    fn sort<'a>(&mut self, line: &'a str, number: u16) -> Option<&'a str> {
        let (first, rest) = line.split_once(' ')?;
        if first == "!" {
            self.events.push_back(Values(rest.into()));
        }
        (first == number.to_string()).then_some(rest)
    }

    /// Sends a command, and returns its reply or its error's name.
    pub fn attempt(&mut self, command: &str) -> Result<std::result::Result<Values, String>> {
        let number = self.send(command)?;
        self.reply(number)
    }

    /// Sends a command that has to work.
    pub fn ask(&mut self, command: &str) -> Result<Values> {
        let reply = self.attempt(command)?;
        reply.map_err(|error| format!("\"{command}\" got {error}").into())
    }

    /// Starts a move, and returns its number.
    pub fn begin(&mut self, command: &str) -> Result<u16> {
        self.ask(command)?;
        Ok(self.number)
    }

    /// Sends a command until it stops failing with one of `errors`.
    pub fn insist(&mut self, command: &str, errors: &[&str]) -> Result<()> {
        let end = Instant::now() + SOON;
        loop {
            match self.attempt(command)? {
                Ok(_) => return Ok(()),
                Err(why) if errors.contains(&&*why) && Instant::now() < end => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(why) => return Err(format!("\"{command}\" got {why}").into()),
            }
        }
    }

    /// The first event that starts with `start`, saying nothing while it waits.
    pub fn hear(&mut self, start: &str, limit: Duration) -> Result<Option<Values>> {
        let end = Instant::now() + limit;
        loop {
            let at = self
                .events
                .iter()
                .position(|event| event.0.starts_with(start));
            if let Some(event) = at.and_then(|at| self.events.remove(at)) {
                return Ok(Some(event));
            }
            let left = end.saturating_duration_since(Instant::now());
            let Some(line) = self.port.line(left)? else {
                return Ok(None);
            };
            self.sort(&line, 0);
        }
    }

    /// The first event that starts with `start`, keeping the board's host watchdog fed.
    pub fn event(&mut self, start: &str, limit: Duration) -> Result<Values> {
        let end = Instant::now() + limit;
        loop {
            if let Some(event) = self.hear(start, PING)? {
                return Ok(event);
            }
            if Instant::now() >= end {
                return Err(format!("no \"! {start}\" in {limit:?}").into());
            }
            self.ask("ping")?;
        }
    }

    /// Waits for the end of the move with this number, checks its result, and returns where it
    /// ended.
    pub fn ended(&mut self, number: u16, result: &str) -> Result<i32> {
        let end = self.event(&format!("end {number} "), Duration::from_secs(20))?;
        if end.text("result")? != result {
            return Err(format!("\"{}\", not {result}", end.0).into());
        }
        end.get("pos")
    }

    /// Waits, keeping the host watchdog fed.
    pub fn pause(&mut self, ms: u64) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.ask("ping")?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(PING));
        }
    }

    /// Checks which one input is open, or `-` for none.
    pub fn sees(&mut self, open: &str) -> Result<()> {
        let status = self.ask("status")?;
        let found = status.text("open")?;
        if found != open {
            return Err(format!("the open inputs are {found}, not {open}").into());
        }
        Ok(())
    }

    pub fn forget_events(&mut self) {
        self.events.clear();
    }

    pub fn set_dtr(&mut self, on: bool) -> Result<()> {
        self.port.set_dtr(on)
    }
}

/// An axis's speeds, and its acceleration.
#[derive(Clone, Copy)]
pub struct Speeds {
    pub start: u32,
    pub top: u32,
    pub accel: u32,
}

pub struct Rig {
    pub board: Board,
    pub fixture: Port,
    /// Opens the board's port again after it has reset.
    reopen: Box<dyn FnMut() -> Result<Port>>,
    /// The fixture's count where each axis's position is 0.
    zero: [i32; AXES],
}

impl Rig {
    pub fn new(
        board: Port,
        mut fixture: Port,
        reopen: Box<dyn FnMut() -> Result<Port>>,
    ) -> Result<Self> {
        let mut board = Board::new(board);
        let found = board.ask("hello")?;
        if found.text("board")? != "pico" {
            return Err(format!("the board isn't a pico: \"{}\"", found.0).into());
        }
        if fixture.ask("hello")?.text("board")? != "hil" {
            return Err("the fixture's port has something else on it".into());
        }
        if board.attempt("watch on=0")?.is_err() {
            return Err("the board's firmware was built without --features hil".into());
        }
        let mut rig = Self {
            board,
            fixture,
            reopen,
            zero: [0; AXES],
        };
        rig.fresh()?;
        Ok(rig)
    }

    /// Puts everything back as a reset leaves it, but for the axes' configuration.
    pub fn fresh(&mut self) -> Result<()> {
        self.fixture.ask("close")?;
        self.fixture.ask("power on=1")?;
        for axis in 0..AXES {
            self.fixture.ask(&format!("heat axis={axis} on=0"))?;
        }
        self.board.ask("watch on=0")?;
        self.board.ask("halt all")?;
        for axis in 0..AXES {
            self.board.insist(&format!("disable {axis}"), &["busy"])?;
        }
        for input in INPUTS {
            self.board.ask(&format!("input {input} role=none"))?;
        }
        self.board.ask("watchdog ms=1000")?;
        self.clear()?;
        self.board.forget_events();
        self.set_zero()
    }

    /// Clears every fault, once the inputs have been closed for long enough and the drivers are
    /// set up.
    pub fn clear(&mut self) -> Result<()> {
        self.board.insist("clear all", &["tripped", "faulted"])
    }

    /// Configures an axis to creep any distance at its start speed.
    pub fn configure(&mut self, axis: usize, speeds: Speeds) -> Result<()> {
        let Speeds { start, top, accel } = speeds;
        // The start speed can't go over the top one, whichever was there before.
        for values in [
            "start=4 home_sps=4 current=400 microsteps=16".into(),
            format!("top={top} accel={accel}"),
            format!("start={start}"),
            "min=-1000000 max=1000000 unhomed_max=1000000".into(),
        ] {
            self.board.ask(&format!("config {axis} {values}"))?;
        }
        Ok(())
    }

    /// Turns every driver on, once its settings have read back.
    pub fn enable(&mut self) -> Result<()> {
        for axis in 0..AXES {
            self.board.insist(&format!("enable {axis}"), &["driver"])?;
        }
        Ok(())
    }

    /// Homes every axis, each to its own switch, by opening and closing the switches as they go.
    pub fn home(&mut self, top: u32, accel: u32) -> Result<()> {
        /// Steps a second, and steps. So it takes half a second to back off.
        const START: u32 = 2_000;
        const BACKOFF: u32 = 1_000;

        for (axis, input) in INPUTS.iter().enumerate().take(AXES) {
            let speeds = Speeds {
                start: START,
                top,
                accel,
            };
            self.configure(axis, speeds)?;
            self.board.ask(&format!(
                "config {axis} home_dir=- home_sps={START} home_travel=100000 \
                 home_backoff={BACKOFF} home_pos=0"
            ))?;
            self.board
                .ask(&format!("input {input} role=limit axis={axis} dir=-"))?;
        }
        self.enable()?;
        let mut homes = vec![];
        for axis in 0..AXES {
            homes.push(self.board.begin(&format!("home {axis}"))?);
        }
        // Once for each seek. The second starts after the axis has backed off.
        for wait in [50, 600] {
            self.board.pause(wait)?;
            self.facing(0)?;
            for switch in 0..AXES {
                self.fixture.ask(&format!("open switch={switch}"))?;
            }
            self.board.pause(150)?;
            self.facing(0b1111)?;
            self.fixture.ask("close")?;
        }
        for home in homes {
            let at = self.board.ended(home, "done")?;
            if at != 0 {
                return Err(format!("homed to {at}").into());
            }
        }
        self.set_zero()
    }

    /// Checks which axes' direction pins are forward, a bit each.
    pub fn facing(&mut self, forward: u8) -> Result<()> {
        let found: u8 = self.fixture.ask("pins")?.get("forward")?;
        if found != forward {
            return Err(format!("the directions are {found:04b}, not {forward:04b}").into());
        }
        Ok(())
    }

    /// Checks which drivers are on, a bit each.
    pub fn enabled(&mut self, axes: u8) -> Result<()> {
        let found: u8 = self.fixture.ask("pins")?.get("enabled")?;
        if found != axes {
            return Err(format!("the enables are {found:04b}, not {axes:04b}").into());
        }
        Ok(())
    }

    /// The fixture's count of each axis's steps.
    pub fn counts(&mut self) -> Result<[i32; AXES]> {
        self.fixture.ask("count")?.axes("c")
    }

    fn positions(&mut self) -> Result<Vec<i32>> {
        self.board.ask("status")?.list("pos")
    }

    fn set_zero(&mut self) -> Result<()> {
        let counts = self.counts()?;
        for (axis, position) in self.positions()?.into_iter().enumerate().take(AXES) {
            self.zero[axis] = counts[axis].wrapping_sub(position);
        }
        Ok(())
    }

    /// Checks every axis has stopped where the board says, by the steps the fixture counted.
    pub fn agree(&mut self) -> Result<()> {
        let counts = self.counts()?;
        for (axis, position) in self.positions()?.into_iter().enumerate().take(AXES) {
            let counted = counts[axis].wrapping_sub(self.zero[axis]);
            if counted != position {
                let wrong = format!("axis {axis} is at {position}, and its steps make {counted}");
                return Err(wrong.into());
            }
        }
        Ok(())
    }

    /// Waits for the board to come back from a reset, and returns its `hello`.
    pub fn reconnect(&mut self) -> Result<Values> {
        let end = Instant::now() + RESET;
        // Held open, it could make the new one come back under another name. It can still be there
        // at first.
        self.board.port.close();
        thread::sleep(Duration::from_millis(500));
        loop {
            let opened = (self.reopen)().and_then(|port| {
                let mut board = Board::new(port);
                let hello = board.ask("hello")?;
                Ok((board, hello))
            });
            match opened {
                Ok((board, hello)) => {
                    self.board = board;
                    return Ok(hello);
                }
                Err(error) if Instant::now() >= end => return Err(error),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

impl Drop for Rig {
    /// Closes the switches, so no line is left high for a board that's about to be unplugged.
    fn drop(&mut self) {
        if self.fixture.send("close\n").is_ok() {
            thread::sleep(Duration::from_millis(50));
        }
    }
}
