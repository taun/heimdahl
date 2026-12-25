// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! What the host can ask for, and how a line says it.

use core::str::{FromStr, SplitAsciiWhitespace};

use crate::config::{Direction, KEYS, flag};

/// Why a command was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadArg,
    BadLine,
    Busy,
    Disabled,
    Driver,
    Faulted,
    NotConfigured,
    NotHomed,
    ProbeMax,
    SoftLimit,
    TooFast,
    Tripped,
    Unknown,
}

impl Error {
    /// The word the protocol uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::BadArg => "bad_arg",
            Self::BadLine => "bad_line",
            Self::Busy => "busy",
            Self::Disabled => "disabled",
            Self::Driver => "driver",
            Self::Faulted => "faulted",
            Self::NotConfigured => "not_configured",
            Self::NotHomed => "not_homed",
            Self::ProbeMax => "probe_max",
            Self::SoftLimit => "soft_limit",
            Self::TooFast => "too_fast",
            Self::Tripped => "tripped",
            Self::Unknown => "unknown",
        }
    }
}

/// One axis, or all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    One(usize),
    All,
}

impl Which {
    pub fn has(self, axis: usize) -> bool {
        self == Self::All || self == Self::One(axis)
    }
}

/// What an input guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Limit(usize, Direction),
    Probe(usize, Direction),
    Estop,
}

/// Where a move ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    To(i32),
    By(i32),
}

/// What a line asks for.
#[allow(
    clippy::large_enum_variant,
    reason = "there's one at a time, and nothing to box it with"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Hello,
    Ping,
    Status(Which),
    Config(usize, [Option<&'a str>; KEYS.len()]),
    /// The input's name, and its role or `None` to take it away.
    Input {
        name: &'a str,
        role: Option<Role>,
        cuts_power: bool,
    },
    Watchdog(u32),
    Report(u32),
    Enable(usize),
    Disable(usize),
    Home(usize),
    Move {
        axis: usize,
        target: Target,
        sps: Option<u32>,
        accel: Option<u32>,
    },
    Probe {
        axis: usize,
        to: i32,
        sps: u32,
    },
    Stop(Which),
    Halt(Which),
    Clear(Which),
    Bootloader,
}

/// A numbered line, and what it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request<'a> {
    pub number: u16,
    pub command: Result<Command<'a>, Error>,
}

impl<'a> Request<'a> {
    /// Reads a line, for a board with `axes`. `None` if it has no number to answer to.
    pub fn parse(line: &'a [u8], axes: usize) -> Option<Self> {
        let line = str::from_utf8(line).ok().filter(|line| line.is_ascii())?;
        let mut words = Words {
            words: line.split_ascii_whitespace(),
            axes,
        };
        let number = words.words.next()?.parse().ok().filter(|n| *n > 0)?;
        let verb = words.words.next()?;
        Some(Self {
            number,
            command: words.command(verb),
        })
    }
}

/// The words after the verb.
struct Words<'a> {
    words: SplitAsciiWhitespace<'a>,
    axes: usize,
}

impl<'a> Words<'a> {
    fn command(mut self, verb: &str) -> Result<Command<'a>, Error> {
        Ok(match verb {
            "hello" => self.end(Command::Hello)?,
            "ping" => self.end(Command::Ping)?,
            "bootloader" => self.end(Command::Bootloader)?,
            "status" => match self.words.next() {
                None => Command::Status(Which::All),
                Some(axis) => {
                    let axis = self.axis_in(axis)?;
                    self.end(Command::Status(Which::One(axis)))?
                }
            },
            "config" => Command::Config(self.axis()?, self.keys(KEYS)?),
            "input" => self.input()?,
            "watchdog" => {
                let [ms] = self.keys(["ms"])?;
                Command::Watchdog(within(ms, 50, 10_000)?)
            }
            "report" => {
                let [hz] = self.keys(["hz"])?;
                Command::Report(within(hz, 0, 50)?)
            }
            "enable" => {
                let axis = self.axis()?;
                self.end(Command::Enable(axis))?
            }
            "disable" => {
                let axis = self.axis()?;
                self.end(Command::Disable(axis))?
            }
            "home" => {
                let axis = self.axis()?;
                self.end(Command::Home(axis))?
            }
            "move" => {
                let axis = self.axis()?;
                let [to, by, sps, accel] = self.keys(["to", "by", "sps", "accel"])?;
                let target = match (to, by) {
                    (Some(to), None) => Target::To(number(to)?),
                    (None, Some(by)) => Target::By(number(by)?),
                    _ => return Err(Error::BadArg),
                };
                Command::Move {
                    axis,
                    target,
                    sps: sps.map(number).transpose()?,
                    accel: accel.map(number).transpose()?,
                }
            }
            "probe" => {
                let axis = self.axis()?;
                let [to, sps] = self.keys(["to", "sps"])?;
                Command::Probe {
                    axis,
                    to: number(to.ok_or(Error::BadArg)?)?,
                    sps: number(sps.ok_or(Error::BadArg)?)?,
                }
            }
            "stop" => {
                let which = self.which()?;
                self.end(Command::Stop(which))?
            }
            "halt" => {
                let which = self.which()?;
                self.end(Command::Halt(which))?
            }
            "clear" => {
                let which = self.which()?;
                self.end(Command::Clear(which))?
            }
            _ => return Err(Error::Unknown),
        })
    }

    fn input(&mut self) -> Result<Command<'a>, Error> {
        let name = self.words.next().ok_or(Error::BadArg)?;
        let [role, axis, dir, cuts_power] = self.keys(["role", "axis", "dir", "cuts_power"])?;
        let guards = match (axis, dir) {
            (Some(axis), Some(dir)) => Some((self.axis_in(axis)?, Direction::parse(dir)?)),
            (None, None) => None,
            _ => return Err(Error::BadArg),
        };
        let role = match (role, guards) {
            (Some("limit"), Some((axis, dir))) => Some(Role::Limit(axis, dir)),
            (Some("probe"), Some((axis, dir))) => Some(Role::Probe(axis, dir)),
            (Some("estop"), None) => Some(Role::Estop),
            (Some("none"), None) => None,
            _ => return Err(Error::BadArg),
        };
        let cuts_power = cuts_power.map_or(Ok(false), flag)?;
        if cuts_power && role.is_none() {
            return Err(Error::BadArg);
        }
        Ok(Command::Input {
            name,
            role,
            cuts_power,
        })
    }

    /// `command`, if nothing's left.
    fn end(&mut self, command: Command<'a>) -> Result<Command<'a>, Error> {
        match self.words.next() {
            None => Ok(command),
            Some(_) => Err(Error::BadArg),
        }
    }

    fn axis(&mut self) -> Result<usize, Error> {
        let axis = self.words.next().ok_or(Error::BadArg)?;
        self.axis_in(axis)
    }

    fn axis_in(&self, text: &str) -> Result<usize, Error> {
        number(text)
            .ok()
            .filter(|n| *n < self.axes)
            .ok_or(Error::BadArg)
    }

    fn which(&mut self) -> Result<Which, Error> {
        match self.words.next().ok_or(Error::BadArg)? {
            "all" => Ok(Which::All),
            axis => self.axis_in(axis).map(Which::One),
        }
    }

    /// The value of each key. A key that isn't in `names`, or comes twice, is refused, so a
    /// typo can't drop a speed or a limit.
    fn keys<const N: usize>(&mut self, names: [&str; N]) -> Result<[Option<&'a str>; N], Error> {
        let mut values = [None; N];
        for word in self.words.by_ref() {
            let (key, value) = word.split_once('=').ok_or(Error::BadArg)?;
            let slot = names
                .iter()
                .position(|name| *name == key)
                .and_then(|index| values.get_mut(index))
                .filter(|slot| slot.is_none())
                .ok_or(Error::BadArg)?;
            *slot = Some(value);
        }
        Ok(values)
    }
}

fn number<T: FromStr>(text: &str) -> Result<T, Error> {
    text.parse().map_err(|_| Error::BadArg)
}

fn within(text: Option<&str>, least: u32, most: u32) -> Result<u32, Error> {
    let value = number(text.ok_or(Error::BadArg)?)?;
    if (least..=most).contains(&value) {
        Ok(value)
    } else {
        Err(Error::BadArg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(line: &str) -> Result<Command<'_>, Error> {
        Request::parse(line.as_bytes(), 4).unwrap().command
    }

    #[test]
    fn reads_the_spec_examples() {
        assert_eq!(
            Request::parse(b"7 move 2 to=12800\r", 4),
            Some(Request {
                number: 7,
                command: Ok(Command::Move {
                    axis: 2,
                    target: Target::To(12_800),
                    sps: None,
                    accel: None,
                }),
            })
        );
        assert_eq!(
            parse("8 probe 2 to=16000 sps=800"),
            Ok(Command::Probe {
                axis: 2,
                to: 16_000,
                sps: 800,
            })
        );
        assert_eq!(
            parse("9 input probe role=limit axis=2 dir=+ cuts_power=1"),
            Ok(Command::Input {
                name: "probe",
                role: Some(Role::Limit(2, Direction::Plus)),
                cuts_power: true,
            })
        );
    }

    #[test]
    fn has_no_number_to_answer() {
        for line in ["", "ping", "0 ping", "65536 ping", "-1 ping", "5", "é"] {
            assert_eq!(Request::parse(line.as_bytes(), 4), None, "{line:?}");
        }
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert_eq!(parse("1 jump 2"), Err(Error::Unknown));
        for line in [
            "1 ping now",
            "1 move 4 to=1",
            "1 move 2",
            "1 move 2 to=1 by=1",
            "1 move 2 to=1 to=2",
            "1 move 2 to=1 speed=5",
            "1 move 2 to=1 sps",
            "1 move 2 to=99999999999",
            "1 probe 2 to=5",
            "1 input x role=limit axis=1",
            "1 input x role=estop axis=1 dir=+",
            "1 input x role=none cuts_power=1",
            "1 watchdog ms=49",
            "1 report hz=51",
            "1 stop",
        ] {
            assert_eq!(parse(line), Err(Error::BadArg), "{line}");
        }
    }

    /// Lines built from the protocol's own words, so they get past the first check.
    fn any_line() -> impl Strategy<Value = String> {
        let word = prop_oneof![
            Just("move"),
            Just("config"),
            Just("input"),
            Just("probe"),
            Just("status"),
            Just("all"),
            Just("2"),
            Just("9"),
            Just("x_stop"),
            Just("to=5"),
            Just("by=-5"),
            Just("sps="),
            Just("=1"),
            Just("role=limit"),
            Just("axis=1"),
            Just("dir=+"),
            Just("cuts_power=1"),
            Just("current=800"),
            Just("\u{7f}"),
            Just("=="),
        ];
        proptest::collection::vec(word, 0..8).prop_map(|words| format!("1 {}", words.join(" ")))
    }

    proptest! {
        #[test]
        fn never_panics_on_bytes(line in proptest::collection::vec(any::<u8>(), 0..200)) {
            let _ = Request::parse(&line, 4);
        }

        #[test]
        fn never_panics_on_its_own_words(line in any_line()) {
            let _ = Request::parse(line.as_bytes(), 4);
        }
    }
}
