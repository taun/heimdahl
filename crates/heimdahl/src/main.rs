// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The firmware. It moves bytes and pins for `heimdahl-core`, which decides everything.

#![no_std]
#![no_main]

use core::panic::PanicInfo;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_rp::peripherals::{PIO0, UART1};
use embassy_rp::{bind_interrupts, pio, uart};
use embassy_time::{Duration, Timer};
use heimdahl::board::Board;
use heimdahl::control::Control;
use heimdahl::reset;
use heimdahl::usb::{Answer, Port};
use heimdahl::wire::Wire;
use heimdahl_core::report::Reply;

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    UART1_IRQ => uart::BufferedInterruptHandler<UART1>;
});

/// How long the host has to read the reply to `bootloader`.
const LINGER: Duration = Duration::from_millis(200);

/// How long to wait when no driver is due anything.
const DRIVERS_IDLE: Duration = Duration::from_millis(1);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let cause = reset::cause();
    let board = Board::new(embassy_rp::init(Default::default()));
    let (control, wire, usb) = Control::new(board, Irqs, cause);
    if let Ok(mut port) = Port::new(usb, "heimdahl", spawner) {
        let mut host = Host { control: &control };
        let protocol = port.serve(&mut host, || control.host_closed());
        join(reset::checking_in(protocol), ask_drivers(&control, wire)).await;
    }
}

/// The host's side of the machine.
struct Host<'a> {
    control: &'a Control,
}

impl Answer for Host<'_> {
    async fn answer(&mut self, line: &[u8]) -> Reply {
        #[cfg(feature = "hil")]
        if let Some(reply) = heimdahl::bench::answer(line) {
            return reply;
        }
        self.control.command(line)
    }

    fn event(&mut self) -> Option<Reply> {
        self.control.next_event()
    }

    async fn sent(&mut self) {
        if self.control.is_leaving() {
            Timer::after(LINGER).await;
            reset::to_bootloader();
        }
    }
}

/// Asks the drivers what the machine wants to know, for good.
async fn ask_drivers(control: &Control, mut wire: Wire) -> ! {
    loop {
        match control.driver_request() {
            Some(request) => {
                let answer = wire.ask(&request).await;
                control.driver_answer(answer.as_ref());
            }
            None => Timer::after(DRIVERS_IDLE).await,
        }
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    reset::panicked()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_: &cortex_m_rt::ExceptionFrame) -> ! {
    reset::panicked()
}
