// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The stop: the interrupt that sees a switch open and stops the step generators itself.

use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
use embassy_rp::gpio::Level;
use embassy_rp::pac;

use crate::atomic::Atomic;
use crate::board::SWITCHES;

struct Guard {
    /// Which of the bank's 4 interrupt registers has this pin, and its trip edge's bit there.
    register: usize,
    edge: u32,
    gpio: u32,
    high: bool,
    /// The axes it halts, a bit each.
    axes: AtomicU8,
}

const fn guard(index: usize) -> Guard {
    let switch = SWITCHES[index];
    let high = matches!(switch.tripped, Level::High);
    // Each pin has 4 bits: low level, high level, falling edge, rising edge.
    let register = switch.gpio as usize / 8 % 4;
    let edge = 1 << (switch.gpio % 8 * 4 + if high { 3 } else { 2 });
    Guard {
        register,
        edge,
        gpio: 1 << switch.gpio,
        high,
        axes: AtomicU8::new(0),
    }
}

// In RAM with the handler, so neither waits for flash.
#[unsafe(link_section = ".data.guards")]
static GUARDS: [Guard; SWITCHES.len()] =
    [guard(0), guard(1), guard(2), guard(3), guard(4), guard(5)];

/// The axes a trip has halted, until `clear`.
#[unsafe(link_section = ".data.halted")]
static HALTED: AtomicU8 = AtomicU8::new(0);

/// The switches that have tripped, until `clear`.
#[unsafe(link_section = ".data.tripped")]
static TRIPPED: AtomicU8 = AtomicU8::new(0);

/// The GPIO bank's interrupt, at the highest priority. It stops the axes the switch guards and
/// records why. The step feed does the rest, within a millisecond.
///
/// The step pin freezes where it is, so a step that has started stays high until the feed
/// settles the axis, and no driver misses a step that's counted.
///
/// # Safety
///
/// Only for the vector table.
#[unsafe(link_section = ".data.on_edge")]
#[inline(never)]
pub(crate) unsafe extern "C" fn on_edge() {
    let mut halt = 0;
    let mut tripped = 0;
    let mut bit = 1;
    for guard in &GUARDS {
        // The `% 4` leaves the compiler no panic to put here.
        if pac::IO_BANK0.int_proc(0).ints(guard.register % 4).read().0 & guard.edge != 0 {
            pac::PIO0
                .ctrl()
                .clear_bits(|w| w.0 = u32::from(guard.axes.load(Relaxed)));
            halt |= guard.axes.load(Relaxed);
            tripped |= bit;
            pac::IO_BANK0
                .intr(guard.register % 4)
                .write(|w| w.0 = guard.edge);
        }
        bit <<= 1;
    }
    // Nothing preempts this, and the only other writer is `clear`, in a critical section.
    HALTED.store(HALTED.load(Relaxed) | halt, Relaxed);
    TRIPPED.store(TRIPPED.load(Relaxed) | tripped, Relaxed);
}

/// Turns on the trip edge of every switch.
pub(crate) fn listen() {
    for guard in &GUARDS {
        pac::IO_BANK0
            .intr(guard.register % 4)
            .write(|w| w.0 = guard.edge);
        pac::IO_BANK0
            .int_proc(0)
            .inte(guard.register)
            .set_bits(|w| w.0 = guard.edge);
    }
}

/// Sets the axes that switch `index` halts, a bit each. `false` if there's no such switch.
pub fn arm(index: usize, axes: u8) -> bool {
    GUARDS
        .get(index)
        .map(|guard| guard.axes.store(axes, Relaxed))
        .is_some()
}

/// The axes that a trip has halted, a bit each.
pub fn halted() -> u8 {
    HALTED.load(Relaxed)
}

/// The switches that have tripped, a bit each.
pub fn tripped() -> u8 {
    TRIPPED.load(Relaxed)
}

/// The axes that can't move, a bit each: halted, or guarded by a switch that's open now. An edge
/// never comes for a switch that's already open.
pub(crate) fn blocked() -> u8 {
    let levels = pac::SIO.gpio_in(0).read();
    let open = |guard: &&Guard| (levels & guard.gpio != 0) == guard.high;
    GUARDS
        .iter()
        .filter(open)
        .fold(halted(), |axes, guard| axes | guard.axes.load(Relaxed))
}

/// Forgets every trip, and returns the axes they had halted, a bit each.
pub(crate) fn clear() -> u8 {
    critical_section::with(|_| {
        let halted = HALTED.load(Relaxed);
        HALTED.store(0, Relaxed);
        TRIPPED.store(0, Relaxed);
        halted
    })
}
