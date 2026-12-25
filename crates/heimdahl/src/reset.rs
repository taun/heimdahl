// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Why the board reset, the watchdog that resets it, and the ways out: a panic and the bootloader.

use core::future::Future;
use core::pin::pin;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use embassy_futures::select::{Either, select};
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::rom_data::reset_to_usb_boot;
use embassy_rp::watchdog::Watchdog;
use embassy_rp::{Peri, pac};
use embassy_time::{Duration, Timer};
use heimdahl_core::machine::Reset;

use crate::board::ENABLE_BITS;
use crate::stepper;

/// How long the board can go without a tick or the protocol task before it resets.
const TIMEOUT: Duration = Duration::from_millis(100);

/// How often the protocol task shows it's running.
const CHECK_IN: Duration = Duration::from_millis(10);

// Marks in a scratch register, which outlives a watchdog reset but not the others.
const RUNNING: u32 = 0x7275_6e21;
const PANICKED: u32 = 0x6f6f_7073;

/// The protocol task has run since the watchdog was last fed.
static CHECKED_IN: AtomicBool = AtomicBool::new(false);

/// Why the board last reset. Call it before the watchdog starts.
///
/// Flashing resets through the watchdog too, so one only counts if heimdahl was running.
pub fn cause() -> Reset {
    let reason = pac::WATCHDOG.reason().read();
    let fired = reason.timer() || reason.force();
    match pac::WATCHDOG.scratch0().read() {
        PANICKED if fired => Reset::Panic,
        RUNNING if fired => Reset::Watchdog,
        _ if pac::VREG_AND_CHIP_RESET.chip_reset().read().had_run() => Reset::Pin,
        _ => Reset::PowerOn,
    }
}

pub(crate) fn start_watchdog(watchdog: Peri<'static, WATCHDOG>) {
    pac::WATCHDOG.scratch0().write_value(RUNNING);
    Watchdog::new(watchdog).start(TIMEOUT);
}

/// Feeds the watchdog if the protocol task has checked in. The tick calls this, so it takes both.
pub(crate) fn feed_watchdog() {
    if CHECKED_IN.load(Relaxed) {
        CHECKED_IN.store(false, Relaxed);
        // It counts down by 2 a microsecond, by the RP2040's erratum E1.
        let load = pac::watchdog::regs::Load(2 * TIMEOUT.as_micros() as u32);
        pac::WATCHDOG.load().write_value(load);
    }
}

/// Runs the protocol task, and checks in for it each time it lets go of the executor.
pub async fn checking_in<F: Future>(task: F) -> F::Output {
    let mut task = pin!(task);
    loop {
        CHECKED_IN.store(true, Relaxed);
        if let Either::First(output) = select(&mut task, Timer::after(CHECK_IN)).await {
            return output;
        }
    }
}

/// Goes to the USB bootloader. The machine has turned the drivers off.
pub fn to_bootloader() {
    // Whatever flashes the board resets it again, and that isn't the watchdog's doing.
    pac::WATCHDOG.scratch0().write_value(0);
    cortex_m::interrupt::disable();
    reset_to_usb_boot(0, 0);
}

/// Stops the axes, turns the drivers off and resets, for a panic.
pub fn panicked() -> ! {
    cortex_m::interrupt::disable();
    stepper::stop_all();
    pac::SIO.gpio_out(0).value_set().write_value(ENABLE_BITS);
    pac::WATCHDOG.scratch0().write_value(PANICKED);
    // SAFETY: nothing else runs from here.
    Watchdog::new(unsafe { WATCHDOG::steal() }).trigger_reset();
    loop {
        cortex_m::asm::nop();
    }
}
