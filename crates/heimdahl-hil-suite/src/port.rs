// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A Pico's serial port: a line out, a line back.

use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

use heimdahl_core::line::Line;
use serialport::{SerialPort, SerialPortType};

use crate::Result;

/// How long a port says nothing for before it's taken to be quiet.
const QUIET: Duration = Duration::from_millis(100);

pub struct Port {
    name: &'static str,
    reader: BufReader<Box<dyn SerialPort>>,
}

/// An `ok` reply's values.
pub struct Values(String);

impl Values {
    pub fn get<T: std::str::FromStr>(&self, key: &str) -> Result<T> {
        Line::parse(self.0.as_bytes())
            .and_then(|line| line.number(key))
            .ok_or_else(|| format!("no {key} in \"{}\"", self.0).into())
    }

    /// The values of `key` for axes 0 to 3.
    pub fn axes<T: std::str::FromStr>(&self, key: &str) -> Result<[T; 4]> {
        let get = |axis: usize| self.get(&format!("{key}{axis}"));
        Ok([get(0)?, get(1)?, get(2)?, get(3)?])
    }
}

impl Port {
    /// Opens `path`, or the only port whose USB product is `product`, and checks it's `board`.
    pub fn open(path: Option<String>, product: &'static str, board: &str) -> Result<Self> {
        let path = path.map_or_else(|| find(product), Ok)?;
        let mut port = serialport::new(path, 115_200).timeout(QUIET).open()?;
        // A run that was cut short can leave replies on their way.
        while port.read(&mut [0; 256]).is_ok_and(|len| len > 0) {}
        port.set_timeout(Duration::from_secs(2))?;
        let mut port = Self {
            name: product,
            reader: BufReader::new(port),
        };
        let found: String = port.ask("hello")?.get("board")?;
        if found != board {
            return Err(format!("the {product} port has the {found} board on it").into());
        }
        Ok(port)
    }

    /// Sends a command and returns what its `ok` says. An `err` is an error here.
    pub fn ask(&mut self, command: &str) -> Result<Values> {
        self.send(&format!("{command}\n"))?;
        self.reply(command)
    }

    /// Sends lines without waiting for them to go, or for their replies.
    pub fn send(&mut self, lines: &str) -> Result<()> {
        Ok(self.reader.get_mut().write_all(lines.as_bytes())?)
    }

    /// How many bytes of replies have come and haven't been read.
    pub fn waiting(&self) -> Result<usize> {
        Ok(self.reader.buffer().len() + self.reader.get_ref().bytes_to_read()? as usize)
    }

    /// Reads the next reply, to `command`.
    pub fn reply(&mut self, command: &str) -> Result<Values> {
        let mut line = String::new();
        self.reader
            .read_line(&mut line)
            .map_err(|error| format!("{}: no reply to \"{command}\": {error}", self.name))?;
        let line = line.trim_end().to_owned();
        if line.split(' ').next() != Some("ok") {
            return Err(format!("{}: \"{command}\" got \"{line}\"", self.name).into());
        }
        Ok(Values(line))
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
