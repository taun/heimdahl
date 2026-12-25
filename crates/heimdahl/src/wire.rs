// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The one wire to the drivers' UARTs. It echoes everything sent.

use embassy_futures::poll_once;
use embassy_rp::interrupt::typelevel::{Binding, UART1_IRQ};
use embassy_rp::pac;
use embassy_rp::peripherals::{PIN_8, PIN_9, UART1};
use embassy_rp::uart::{BufferedInterruptHandler, BufferedUart, Config};
use embassy_rp::{Peri, gpio};
use embassy_time::{Duration, Timer, with_timeout};
use embedded_io_async::{Read, Write};
use heimdahl_core::tmc2209::Request;
use static_cell::StaticCell;

/// What the drivers and this run at. A driver works out the rate from each request.
pub const BAUD: u32 = 115_200;

/// How long an exchange can take. The longest is 1.4 ms on the wire, and the UART takes another
/// 0.3 ms to say the last byte is in.
const TIMEOUT: Duration = Duration::from_millis(5);

/// How long the wire is left quiet between exchanges.
const GAP: Duration = Duration::from_micros(300);

/// An answer's bytes, and the most a request has.
const DATAGRAM: usize = 8;

/// The interrupt the UART needs.
pub trait Irqs: Binding<UART1_IRQ, BufferedInterruptHandler<UART1>> + Copy {}

impl<T: Binding<UART1_IRQ, BufferedInterruptHandler<UART1>> + Copy> Irqs for T {}

pub struct Wire {
    uart: BufferedUart,
}

impl Wire {
    /// Call it once.
    pub(crate) fn new(
        (uart, out, back): (
            Peri<'static, UART1>,
            Peri<'static, PIN_8>,
            Peri<'static, PIN_9>,
        ),
        irqs: impl Irqs,
    ) -> Self {
        static OUT: StaticCell<[u8; 32]> = StaticCell::new();
        static BACK: StaticCell<[u8; 32]> = StaticCell::new();
        let pin = gpio::Pin::pin(&*back);
        let mut config = Config::default();
        config.baudrate = BAUD;
        let uart = BufferedUart::new(
            uart,
            out,
            back,
            irqs,
            OUT.init([0; 32]),
            BACK.init([0; 32]),
            config,
        );
        // The UART leaves the pin with no pull, and it floats if the wire is off.
        pac::PADS_BANK0.gpio(pin.into()).modify(|w| w.set_pue(true));
        Self { uart }
    }

    /// Sends a request, and returns the driver's answer if it's a read and one comes.
    pub async fn ask(&mut self, request: &Request) -> Option<[u8; DATAGRAM]> {
        // Anything here is noise, or the end of an answer that came too late.
        while poll_once(self.uart.read(&mut [0; DATAGRAM])).is_ready() {}
        let answer = with_timeout(TIMEOUT, self.exchange(request)).await;
        if answer.is_err() || answer == Ok(None) && request.is_read() {
            // It may still be coming.
            Timer::after(TIMEOUT).await;
        }
        Timer::after(GAP).await;
        answer.ok().flatten()
    }

    async fn exchange(&mut self, request: &Request) -> Option<[u8; DATAGRAM]> {
        let sent = request.bytes();
        self.uart.write_all(sent).await.ok()?;
        let mut echo = [0; DATAGRAM];
        let echo = echo.get_mut(..sent.len())?;
        self.uart.read_exact(echo).await.ok()?;
        if echo != sent || !request.is_read() {
            return None;
        }
        let mut answer = [0; DATAGRAM];
        self.uart.read_exact(&mut answer).await.ok()?;
        Some(answer)
    }
}
