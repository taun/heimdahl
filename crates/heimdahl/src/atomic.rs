// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The RP2040's atomic register writes, so an interrupt and the code it interrupts can change
//! different bits of one register.

use embassy_rp::pac::common::{RW, Reg};

/// Every peripheral register repeats at these offsets. A write there sets or clears bits.
const SET: usize = 0x2000;
const CLEAR: usize = 0x3000;

pub(crate) trait Atomic<T> {
    /// Sets the bits `f` sets.
    fn set_bits(&self, f: impl FnOnce(&mut T));
    /// Clears the bits `f` sets.
    fn clear_bits(&self, f: impl FnOnce(&mut T));
}

impl<T: Copy + Default> Atomic<T> for Reg<T, RW> {
    #[inline(always)]
    fn set_bits(&self, f: impl FnOnce(&mut T)) {
        write_at(self, SET, f);
    }

    #[inline(always)]
    fn clear_bits(&self, f: impl FnOnce(&mut T)) {
        write_at(self, CLEAR, f);
    }
}

#[inline(always)]
fn write_at<T: Copy + Default>(register: &Reg<T, RW>, offset: usize, f: impl FnOnce(&mut T)) {
    let mut bits = T::default();
    f(&mut bits);
    // SAFETY: the RP2040 has this alias for every peripheral outside SIO, and this crate only
    // uses it on those.
    unsafe { register.as_ptr().byte_add(offset).write_volatile(bits) };
}
