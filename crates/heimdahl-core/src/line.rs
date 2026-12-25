// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A line of the protocol: a verb, then `key=value` arguments.

use core::str::FromStr;

/// The longest line, with its newline.
pub const MAX: usize = 128;

/// One line, split into its verb and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub verb: &'a str,
    args: &'a str,
}

impl<'a> Line<'a> {
    /// Splits a line, or `None` if it's blank or isn't ASCII.
    pub fn parse(line: &'a [u8]) -> Option<Self> {
        if !line.is_ascii() {
            return None;
        }
        let line = str::from_utf8(line).ok()?.trim_ascii();
        if line.is_empty() {
            return None;
        }
        let (verb, args) = line.split_once(' ').unwrap_or((line, ""));
        Some(Self { verb, args })
    }

    /// The number given for `key`, or `None` if it's missing or isn't one.
    pub fn number<T: FromStr>(&self, key: &str) -> Option<T> {
        self.args
            .split_ascii_whitespace()
            .filter_map(|arg| arg.split_once('='))
            .find(|(name, _)| *name == key)
            .and_then(|(_, value)| value.parse().ok())
    }
}

/// Collects bytes into lines.
#[derive(Debug)]
pub struct Lines {
    buffer: [u8; MAX],
    len: usize,
    complete: bool,
}

/// A line longer than [`MAX`], dropped whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

impl Lines {
    pub const fn new() -> Self {
        Self {
            buffer: [0; MAX],
            len: 0,
            complete: false,
        }
    }

    /// Adds a byte, and returns the line it ends, without its newline.
    pub fn push(&mut self, byte: u8) -> Option<Result<&[u8], TooLong>> {
        if self.complete {
            self.len = 0;
            self.complete = false;
        }
        if byte == b'\n' {
            self.complete = true;
            let line = self.buffer.get(..self.len).filter(|line| line.len() < MAX);
            return Some(line.ok_or(TooLong));
        }
        if let Some(slot) = self.buffer.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        }
        None
    }
}

impl Default for Lines {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn collect(bytes: &[u8]) -> Vec<Result<Vec<u8>, TooLong>> {
        let mut lines = Lines::new();
        bytes
            .iter()
            .filter_map(|b| lines.push(*b).map(|l| l.map(<[u8]>::to_vec)))
            .collect()
    }

    #[test]
    fn splits_a_verb_and_arguments() {
        let line = Line::parse(b"run axes=15 sps=50000\r").unwrap();
        assert_eq!(line.verb, "run");
        assert_eq!(line.number("sps"), Some(50_000u32));
        assert_eq!(line.number::<u32>("steps"), None);
        assert_eq!(line.number::<u8>("sps"), None);
    }

    #[test]
    fn refuses_blank_and_non_ascii_lines() {
        assert_eq!(Line::parse(b"  \r"), None);
        assert_eq!(Line::parse("é".as_bytes()), None);
    }

    #[test]
    fn takes_a_line_of_128_bytes_and_drops_a_longer_one() {
        let mut bytes = vec![b'a'; MAX - 1];
        bytes.push(b'\n');
        bytes.extend([b'b'; MAX]);
        bytes.extend(b"\nping\n");
        assert_eq!(
            collect(&bytes),
            [Ok(vec![b'a'; MAX - 1]), Err(TooLong), Ok(b"ping".to_vec())]
        );
    }

    proptest! {
        #[test]
        fn never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            for line in collect(&bytes).into_iter().flatten() {
                if let Some(line) = Line::parse(&line) {
                    let _ = line.number::<u32>("a");
                }
            }
        }
    }
}
