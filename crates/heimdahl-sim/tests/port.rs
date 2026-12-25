// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The simulator as a host library meets it: a program, and a serial port.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use serialport::SerialPort;

struct Host {
    program: Child,
    printed: BufReader<ChildStdout>,
    port: Box<dyn SerialPort>,
    replies: BufReader<Box<dyn SerialPort>>,
}

impl Host {
    fn new() -> Self {
        let mut program = Command::new(env!("CARGO_BIN_EXE_heimdahl-sim"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut printed = BufReader::new(program.stdout.take().unwrap());
        let mut path = String::new();
        printed.read_line(&mut path).unwrap();
        // A pseudo-terminal has no real speed, and macOS refuses to set one.
        let port = serialport::new(path.trim(), 0).timeout(Duration::from_secs(5));
        let port = port.open().unwrap();
        let replies = BufReader::new(port.try_clone().unwrap());
        Self {
            program,
            printed,
            port,
            replies,
        }
    }

    fn write(&mut self, text: &str) {
        self.port.write_all(text.as_bytes()).unwrap();
    }

    fn read(&mut self) -> String {
        let mut line = String::new();
        self.replies.read_line(&mut line).unwrap();
        line.trim_end().into()
    }

    #[track_caller]
    fn check(&mut self, line: &str, reply: &str) {
        self.write(&format!("{line}\n"));
        assert_eq!(self.read(), reply, "{line}");
    }

    #[track_caller]
    fn control(&mut self, line: &str, answer: &str) {
        writeln!(self.program.stdin.as_mut().unwrap(), "{line}").unwrap();
        let mut printed = String::new();
        self.printed.read_line(&mut printed).unwrap();
        assert_eq!(printed.trim_end(), answer, "{line}");
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.program.stdin.take());
        let _ = self.program.wait();
    }
}

#[test]
fn serves_the_protocol_on_a_serial_port() {
    let mut host = Host::new();
    host.check("nonsense", "0 err bad_line");
    host.check(&"x".repeat(200), "0 err bad_line");
    host.write("1 hello\n");
    assert!(host.read().starts_with("1 ok protocol=1 "));
    host.check(
        "2 config 0 current=500 microsteps=16 start=1000 top=5000 accel=50000 unhomed_max=500",
        "2 ok",
    );
    host.check("3 input x_stop role=limit axis=0 dir=+", "3 ok");
    host.control("switch x_stop axis=0 above=100", "ok");
    host.control("switch x_stop axis=4 above=100", "err");
    std::thread::sleep(Duration::from_millis(300));
    host.check("4 enable 0", "4 ok");
    host.check("5 move 0 by=50", "5 ok");
    assert_eq!(host.read(), "! end 5 axis=0 result=done pos=50");
    host.check("6 move 0 by=200", "6 ok");
    assert_eq!(host.read(), "! fault axis=0 faults=limit inputs=x_stop");
    assert_eq!(host.read(), "! end 6 axis=0 result=fault pos=100");

    host.control("reset", "ok");
    host.write("7 hello\n");
    assert!(host.read().ends_with(" reset=watchdog"));
    host.write("8 status 0\n");
    let status = host.read();
    assert_eq!(
        status,
        "8 ok state=disabled pos=0 homed=0 faults=- warnings=- open=x_stop"
    );
}

#[test]
fn ends_when_it_goes_to_the_bootloader() {
    let mut host = Host::new();
    host.check("1 bootloader", "1 ok");
    assert!(host.program.wait().unwrap().success());
}

#[test]
fn ends_with_its_standard_input() {
    let mut host = Host::new();
    drop(host.program.stdin.take());
    assert!(host.program.wait().unwrap().success());
}
