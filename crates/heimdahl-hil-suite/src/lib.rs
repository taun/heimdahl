// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The hardware tests, run from the host against both boards. `docs/hil.md` says how.

pub mod checks;
pub mod port;
pub mod rig;
pub mod stop;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
