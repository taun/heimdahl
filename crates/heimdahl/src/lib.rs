// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! heimdahl's firmware for the RP2040. The binary is in `main.rs`. `heimdahl-hil` uses the board's
//! switches and the USB port from here too.

#![no_std]

mod atomic;
#[cfg(feature = "hil")]
pub mod bench;
pub mod board;
pub mod control;
mod guard;
pub mod reset;
mod stepper;
pub mod usb;
mod vectors;
pub mod wire;
