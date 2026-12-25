// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A board's serial port, a line at a time.

use std::io::{self, ErrorKind, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

use serialport::{SerialPort, SerialPortType};

use crate::Result;

/// How long to wait for a reply.
const REPLY: Duration = Duration::from_secs(2);

/// How long to sleep between looks for what's come.
const POLL: Duration = Duration::from_micros(100);

/// How long a port says nothing for before it's taken to be quiet.
const QUIET: Duration = Duration::from_millis(100);

/// What a port is made of. The tests have one with no hardware.
pub trait Link {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Adds what has come to `to`, without waiting for more.
    fn receive(&mut self, to: &mut Vec<u8>) -> io::Result<()>;
    /// Sets DTR, which tells the board whether the port is open.
    fn set_dtr(&mut self, on: bool) -> io::Result<()>;
}

impl Link for Box<dyn SerialPort> {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_all(bytes)
    }

    fn receive(&mut self, to: &mut Vec<u8>) -> io::Result<()> {
        let count = self.bytes_to_read()? as usize;
        let from = to.len();
        to.resize(from + count, 0);
        self.read_exact(&mut to[from..])
    }

    fn set_dtr(&mut self, on: bool) -> io::Result<()> {
        Ok(self.write_data_terminal_ready(on)?)
    }
}

pub struct Port {
    name: &'static str,
    link: Box<dyn Link>,
    received: Vec<u8>,
}

/// The `key=value` words of a line.
#[derive(Clone, Debug)]
pub struct Values(pub String);

impl Values {
    pub fn text(&self, key: &str) -> Result<&str> {
        self.0
            .split(' ')
            .filter_map(|word| word.split_once('='))
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
            .ok_or_else(|| format!("no {key} in \"{}\"", self.0).into())
    }

    pub fn get<T: std::str::FromStr>(&self, key: &str) -> Result<T> {
        let text = self.text(key)?;
        text.parse()
            .map_err(|_| format!("{key} is \"{text}\"").into())
    }

    /// The numbers of `key`, with commas between them.
    pub fn list<T: std::str::FromStr>(&self, key: &str) -> Result<Vec<T>> {
        let all: Option<Vec<T>> = self
            .text(key)?
            .split(',')
            .map(|item| item.parse().ok())
            .collect();
        all.ok_or_else(|| format!("{key} in \"{}\" isn't a list", self.0).into())
    }

    /// The values of `key` for axes 0 to 3, each with its own number after it.
    pub fn axes<T: std::str::FromStr>(&self, key: &str) -> Result<[T; 4]> {
        let get = |axis: usize| self.get(&format!("{key}{axis}"));
        Ok([get(0)?, get(1)?, get(2)?, get(3)?])
    }
}

/// What a port is once it's been let go.
struct Closed;

impl Link for Closed {
    fn send(&mut self, _: &[u8]) -> io::Result<()> {
        Err(ErrorKind::NotConnected.into())
    }

    fn receive(&mut self, _: &mut Vec<u8>) -> io::Result<()> {
        Err(ErrorKind::NotConnected.into())
    }

    fn set_dtr(&mut self, _: bool) -> io::Result<()> {
        Err(ErrorKind::NotConnected.into())
    }
}

impl Port {
    /// Lets go of the port, so it can be opened again.
    pub fn close(&mut self) {
        self.link = Box::new(Closed);
    }

    pub fn new(name: &'static str, link: Box<dyn Link>) -> Self {
        Self {
            name,
            link,
            received: vec![],
        }
    }

    /// Opens `path`, or the only port whose USB product is `product`.
    pub fn open(path: Option<&str>, product: &'static str) -> Result<Self> {
        let path = path.map_or_else(|| find(product), |path| Ok(path.into()))?;
        let port = serialport::new(path, 115_200)
            .timeout(REPLY)
            .dtr_on_open(true)
            .open()?;
        let mut port = Self::new(product, Box::new(port));
        // A run that was cut short can leave replies on their way.
        while port.line(QUIET)?.is_some() {}
        port.received.clear();
        Ok(port)
    }

    /// Sends lines without waiting for their replies.
    pub fn send(&mut self, lines: &str) -> Result<()> {
        let sent = self.link.send(lines.as_bytes());
        sent.map_err(|error| format!("{}: {error}", self.name).into())
    }

    /// The next line, or `None` if there's none after `limit`.
    pub fn line(&mut self, limit: Duration) -> Result<Option<String>> {
        let end = Instant::now() + limit;
        loop {
            if let Some(at) = self.received.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.received.drain(..=at).collect();
                return Ok(Some(String::from_utf8_lossy(&line).trim_end().into()));
            }
            let had = self.received.len();
            match self.link.receive(&mut self.received) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(format!("{}: {error}", self.name).into()),
            }
            if self.received.len() == had {
                if Instant::now() >= end {
                    return Ok(None);
                }
                thread::sleep(POLL);
            }
        }
    }

    /// Sends a command that has no number, and returns its `ok`. An `err` is an error here.
    pub fn ask(&mut self, command: &str) -> Result<Values> {
        self.send(&format!("{command}\n"))?;
        self.reply(command, REPLY)
    }

    /// Reads the reply to `command`, which has been sent.
    pub fn reply(&mut self, command: &str, limit: Duration) -> Result<Values> {
        let line = self.line(limit)?;
        let line = line.ok_or_else(|| format!("{}: no reply to \"{command}\"", self.name))?;
        if line.split(' ').next() != Some("ok") {
            return Err(format!("{}: \"{command}\" got \"{line}\"", self.name).into());
        }
        Ok(Values(line))
    }

    pub fn set_dtr(&mut self, on: bool) -> Result<()> {
        Ok(self.link.set_dtr(on)?)
    }
}

fn find(product: &str) -> Result<String> {
    let mut found = serialport::available_ports()?.into_iter().filter(|port| {
        // macOS lists each port twice. The `tty` one waits for a carrier.
        !port.port_name.starts_with("/dev/tty.")
            && matches!(&port.port_type, SerialPortType::UsbPort(usb)
                if usb.product.as_deref() == Some(product))
    });
    match (found.next(), found.next()) {
        (Some(port), None) => Ok(port.port_name),
        (None, _) => Err(format!("no port for {product}: is it plugged in and flashed?").into()),
        _ => Err(format!("more than one port for {product}: name one").into()),
    }
}
