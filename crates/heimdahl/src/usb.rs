// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The USB serial port, a line at a time.

use core::cell::Cell;
use embassy_executor::{SpawnError, Spawner};
use embassy_futures::select::{Either, select};
use embassy_futures::yield_now;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::{Peri, bind_interrupts};
use embassy_time::{Duration, Timer};
use embassy_usb::class::cdc_acm::{CdcAcmClass, ControlChanged, Receiver, Sender, State};
use embassy_usb::{Builder, UsbDevice};
use heimdahl_core::line::Lines;
use heimdahl_core::report::{MAX, Reply};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// A full-speed bulk packet.
const PACKET: usize = 64;

/// How often to look for an event to send.
const EVENTS: Duration = Duration::from_millis(1);

pub type Usb = Peri<'static, USB>;

type Bus = Driver<'static, USB>;

/// What answers the lines.
#[expect(
    async_fn_in_trait,
    reason = "the executor has one thread, so no future has to be Send"
)]
pub trait Answer {
    /// Answers a line, given without its newline. One that's too long comes as an empty one.
    async fn answer(&mut self, line: &[u8]) -> Reply;

    /// The next line to send that isn't an answer.
    fn event(&mut self) -> Option<Reply> {
        None
    }

    /// An answer has gone out, or its host has closed the port.
    async fn sent(&mut self) {}
}

/// The serial port.
pub struct Port {
    sender: Sender<'static, Bus>,
    receiver: Receiver<'static, Bus>,
    control: ControlChanged<'static>,
}

impl Port {
    /// Starts the port, named `product`. Call it once.
    pub fn new(usb: Usb, product: &'static str, spawner: Spawner) -> Result<Self, SpawnError> {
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
        let (sender, receiver, control) = class.split_with_control();
        Ok(Self {
            sender,
            receiver,
            control,
        })
    }

    /// Answers every line and sends every event, for good, one host at a time. Calls `closed` when
    /// a host closes the port or resets the bus. Unplugging a board that has other power only
    /// suspends the bus, so that isn't seen.
    pub async fn serve(&mut self, answer: &mut impl Answer, closed: impl Fn()) {
        let Self {
            sender,
            receiver,
            control,
        } = self;
        let is_cut = Cell::new(false);
        loop {
            // What the last host sent before it closed mustn't run for the next one.
            select(dtr(control, true), discard(receiver)).await;
            // Dropping the talk drops the rest of its packet, its part of a line, and any reply
            // the host isn't reading. DTR comes first, so nothing that came with its drop runs.
            select(dtr(control, false), talk(sender, receiver, answer, &is_cut)).await;
            closed();
            // The host can close the port before it has read its last answer.
            answer.sent().await;
        }
    }
}

/// Waits until DTR is `on`, as a host sets it when it opens the port.
async fn dtr(control: &ControlChanged<'static>, on: bool) {
    while control.dtr() != on {
        control.control_changed().await;
    }
}

async fn discard(receiver: &mut Receiver<'static, Bus>) -> ! {
    let mut packet = [0; PACKET];
    receiver.wait_connection().await;
    loop {
        let _ = receiver.read_packet(&mut packet).await;
    }
}

/// Talks to one host. `is_cut` is whether the last one's reply was cut short.
async fn talk(
    sender: &mut Sender<'static, Bus>,
    receiver: &mut Receiver<'static, Bus>,
    answer: &mut impl Answer,
    is_cut: &Cell<bool>,
) -> ! {
    let mut lines = Lines::new();
    let mut packet = [0; PACKET];
    if is_cut.get() {
        // The start of that reply can still be on its way. End its line, so that it isn't taken for
        // a whole one.
        write(sender, "?", is_cut).await;
    }
    loop {
        send_events(sender, answer, is_cut).await;
        let read = select(receiver.read_packet(&mut packet), Timer::after(EVENTS)).await;
        let Either::First(Ok(len)) = read else {
            continue;
        };
        for byte in packet.iter().take(len) {
            if let Some(line) = lines.push(*byte) {
                // A host that keeps both buffers busy would never let the USB task see DTR drop.
                yield_now().await;
                let reply = answer.answer(line.unwrap_or_default()).await;
                write(sender, &reply, is_cut).await;
                answer.sent().await;
                send_events(sender, answer, is_cut).await;
            }
        }
    }
}

async fn send_events(
    sender: &mut Sender<'static, Bus>,
    answer: &mut impl Answer,
    is_cut: &Cell<bool>,
) {
    while let Some(event) = answer.event() {
        write(sender, &event, is_cut).await;
    }
}

/// Sends a line, and waits for as long as the host doesn't read. `is_cut` stays set if it's dropped
/// before the end.
async fn write(sender: &mut Sender<'static, Bus>, line: &str, is_cut: &Cell<bool>) {
    is_cut.set(true);
    let mut bytes = heapless::Vec::<u8, MAX>::new();
    // A reply is always a byte shorter than this holds.
    let _ = bytes.extend_from_slice(line.as_bytes());
    let _ = bytes.push(b'\n');
    for packet in bytes.chunks(PACKET) {
        // It only fails for a packet that's too long.
        let _ = sender.write_packet(packet).await;
    }
    if bytes.len().is_multiple_of(PACKET) {
        let _ = sender.write_packet(&[]).await;
    }
    is_cut.set(false);
}

#[embassy_executor::task]
async fn run(mut device: UsbDevice<'static, Driver<'static, USB>>) -> ! {
    device.run().await
}
