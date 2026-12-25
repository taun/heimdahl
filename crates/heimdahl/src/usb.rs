// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The USB serial port, a line at a time.

use embassy_executor::{SpawnError, Spawner};
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::{Peri, bind_interrupts};
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::driver::EndpointError;
use embassy_usb::{Builder, UsbDevice};
use heimdahl_core::line::{Line, Lines, MAX};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// A full-speed bulk packet.
const PACKET: usize = 64;

/// A reply, without its newline.
pub type Reply = heapless::String<{ MAX - 1 }>;

/// What answers the lines.
#[expect(
    async_fn_in_trait,
    reason = "the executor has one thread, so no future has to be Send"
)]
pub trait Answer {
    async fn answer(&mut self, line: Line<'_>) -> Reply;
}

/// The serial port.
pub struct Port {
    class: CdcAcmClass<'static, Driver<'static, USB>>,
}

impl Port {
    /// Starts the port, named `product`. Call it once.
    pub fn new(
        usb: Peri<'static, USB>,
        product: &'static str,
        spawner: Spawner,
    ) -> Result<Self, SpawnError> {
        static CONFIG: StaticCell<[u8; 256]> = StaticCell::new();
        static BOS: StaticCell<[u8; 256]> = StaticCell::new();
        static CONTROL: StaticCell<[u8; 64]> = StaticCell::new();
        static STATE: StaticCell<State> = StaticCell::new();

        // pid.codes keeps this ID for testing. A release needs its own.
        let mut config = embassy_usb::Config::new(0x1209, 0x0001);
        config.manufacturer = Some("heimdahl");
        config.product = Some(product);
        config.max_packet_size_0 = 64;
        let mut builder = Builder::new(
            Driver::new(usb, Irqs),
            config,
            CONFIG.init([0; 256]),
            BOS.init([0; 256]),
            &mut [],
            CONTROL.init([0; 64]),
        );
        let class = CdcAcmClass::new(&mut builder, STATE.init(State::new()), PACKET as u16);
        spawner.spawn(run(builder.build())?);
        Ok(Self { class })
    }

    /// Answers every line, for good.
    pub async fn serve(&mut self, answer: &mut impl Answer) -> ! {
        loop {
            self.class.wait_connection().await;
            // It ends when the host goes. The next one starts clean.
            let _ = self.serve_host(answer).await;
        }
    }

    async fn serve_host(&mut self, answer: &mut impl Answer) -> Result<(), EndpointError> {
        let mut lines = Lines::new();
        let mut packet = [0; PACKET];
        loop {
            let len = self.class.read_packet(&mut packet).await?;
            for byte in packet.iter().take(len) {
                let Some(line) = lines.push(*byte) else {
                    continue;
                };
                let reply = match line.ok().and_then(Line::parse) {
                    Some(line) => answer.answer(line).await,
                    None => error("bad_line"),
                };
                self.write(reply.as_bytes()).await?;
            }
        }
    }

    async fn write(&mut self, reply: &[u8]) -> Result<(), EndpointError> {
        let mut line = heapless::Vec::<u8, MAX>::new();
        // A reply is always a byte shorter than this holds.
        let _ = line.extend_from_slice(reply);
        let _ = line.push(b'\n');
        for packet in line.chunks(PACKET) {
            self.class.write_packet(packet).await?;
        }
        if line.len().is_multiple_of(PACKET) {
            self.class.write_packet(&[]).await?;
        }
        Ok(())
    }
}

/// An `err` reply.
pub fn error(why: &str) -> Reply {
    let mut reply = Reply::new();
    let _ = core::fmt::Write::write_fmt(&mut reply, format_args!("err {why}"));
    reply
}

#[embassy_executor::task]
async fn run(mut device: UsbDevice<'static, Driver<'static, USB>>) -> ! {
    device.run().await
}
