// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Four TMC2209s, as their UART sees them. The board won't enable an axis without one.

use core::cell::RefCell;
use embassy_rp::pac;
use embassy_rp::pac::io::vals::Oeover;
use embassy_rp::pac::pads::vals::Drive;
use embassy_rp::uart::BufferedUart;
use embassy_time::{Duration, with_timeout};
use embedded_io_async::{Read, Write};
use heimdahl::board::{AXES, PROFILE};
use heimdahl_core::tmc2209::Chip;

/// How long the wire is quiet before what's come so far can't be the start of a datagram.
const QUIET: Duration = Duration::from_millis(2);

/// The longest a datagram is.
const DATAGRAM: usize = 8;

/// The bit in a request's register that makes it a write.
const WRITE: u8 = 0x80;

/// The drivers, or `None` with their power off.
pub struct Drivers(RefCell<Option<[Chip; AXES]>>);

impl Drivers {
    pub fn new() -> Self {
        Self(RefCell::new(Some(PROFILE.drivers.map(Chip::new))))
    }

    /// Turns their power on or off. They forget their settings.
    pub fn power(&self, on: bool) {
        self.0.replace(on.then(|| PROFILE.drivers.map(Chip::new)));
    }

    /// Makes one too hot, or lets it cool. `None` if there's no such driver, or no power.
    pub fn heat(&self, axis: usize, hot: bool) -> Option<()> {
        let mut chips = self.0.borrow_mut();
        chips.as_mut()?.get_mut(axis)?.status = if hot { Chip::TOO_HOT } else { 0 };
        Some(())
    }

    fn receive(&self, datagram: &[u8]) -> Option<[u8; DATAGRAM]> {
        let mut chips = self.0.borrow_mut();
        let chips = chips.as_mut()?;
        chips.iter_mut().find_map(|chip| chip.receive(datagram))
    }

    /// Answers the board, for good. `pin` is the UART's output, which shares the wire with its
    /// input and the board.
    pub async fn answer(&self, mut uart: BufferedUart, pin: u8) -> ! {
        drive(pin, false);
        // It has to pull the wire low against the 1 kΩ to the board's output, which rests high.
        pac::PADS_BANK0
            .gpio(pin.into())
            .modify(|w| w.set_drive(Drive::_12M_A));
        let mut datagram = heapless::Vec::<u8, DATAGRAM>::new();
        loop {
            let mut byte = [0];
            match with_timeout(QUIET, uart.read(&mut byte)).await {
                Ok(Ok(1)) => {
                    let _ = datagram.push(byte[0]);
                }
                _ => datagram.clear(),
            }
            let is_read = matches!(datagram[..], [_, _, register, _] if register & WRITE == 0);
            if !is_read && !datagram.is_full() {
                continue;
            }
            if let Some(answer) = self.receive(&datagram) {
                drive(pin, true);
                let _ = uart.write_all(&answer).await;
                // Its echo says when it has gone.
                let mut echo = [0; DATAGRAM];
                let _ = with_timeout(2 * QUIET, uart.read_exact(&mut echo)).await;
                drive(pin, false);
            }
            datagram.clear();
        }
    }
}

/// Drives the wire, or leaves it to the board.
fn drive(pin: u8, on: bool) {
    let output = if on { Oeover::NORMAL } else { Oeover::DISABLE };
    pac::IO_BANK0
        .gpio(pin.into())
        .ctrl()
        .modify(|w| w.set_oeover(output));
}
