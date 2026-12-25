// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The TMC2209's UART: its datagrams, the settings an axis needs, and the checks that they took.
//!
//! [`Driver`] says what to send next and takes the answer, so it knows nothing of the UART. The
//! single wire echoes every byte sent. Dropping the echo is up to whatever has the UART.

/// Bytes in a request to read a register.
const READ: usize = 4;
/// Bytes in a write, or an answer.
const WRITE: usize = 8;

const SYNC: u8 = 0x05;
/// The address in an answer.
const HOST: u8 = 0xff;

const GCONF: u8 = 0x00;
const GSTAT: u8 = 0x01;
const IFCNT: u8 = 0x02;
const SLAVECONF: u8 = 0x03;
const IHOLD_IRUN: u8 = 0x10;
const CHOPCONF: u8 = 0x6c;
const DRV_STATUS: u8 = 0x6f;

/// SpreadCycle, the UART pin for UART only, the microsteps from CHOPCONF, and the step filter that
/// is on after a reset.
const GCONF_BITS: u32 = 1 << 2 | 1 << 6 | 1 << 7 | 1 << 8;
/// Wait 3 byte times before answering, as several drivers on one wire need.
const SLAVECONF_BITS: u32 = 2 << 8;
/// The reset value, with the blank time the data sheet suggests: interpolation to 256
/// microsteps, and the chopper on.
const CHOPCONF_BITS: u32 = 0x1000_0053 | 2 << 15;
const CHOPCONF_VSENSE: u32 = 1 << 17;

const GSTAT_RESET: u32 = 1 << 0;
const GSTAT_DRV_ERR: u32 = 1 << 1;
/// The charge pump is too low, so the motor is off.
const GSTAT_UV_CP: u32 = 1 << 2;

/// Close to too hot.
const STATUS_OTPW: u32 = 1 << 0;
/// Too hot, or a short to ground or the supply on either coil.
const STATUS_FAILED: u32 = 0b11_1110;
const STATUS_OPEN_LOAD: u32 = 0b1100_0000;

/// How often a driver's status is read, in milliseconds.
const POLL_MS: u64 = 100;
/// Answers missed in a row before a driver counts as having lost power.
const MISSES: u8 = 3;

/// The CRC8 of a datagram, least significant bit first.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc, |crc, bit| {
            let feedback = (crc >> 7) ^ (byte >> bit & 1);
            crc << 1 ^ if feedback != 0 { 0x07 } else { 0 }
        })
    })
}

fn write_datagram(address: u8, register: u8, value: u32) -> [u8; WRITE] {
    let [a, b, c, d] = value.to_be_bytes();
    let crc = crc8(&[SYNC, address, register, a, b, c, d]);
    [SYNC, address, register, a, b, c, d, crc]
}

/// The value in an answer, if it's whole and from `register`.
fn read_answer(answer: &[u8; WRITE], register: u8) -> Option<u32> {
    let [_, _, _, a, b, c, d, _] = *answer;
    let value = u32::from_be_bytes([a, b, c, d]);
    (*answer == write_datagram(HOST, register, value)).then_some(value)
}

/// What to put on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    bytes: [u8; WRITE],
    len: usize,
}

impl Request {
    fn read(address: u8, register: u8) -> Self {
        let crc = crc8(&[SYNC, address, register]);
        Self {
            bytes: [SYNC, address, register, crc, 0, 0, 0, 0],
            len: READ,
        }
    }

    fn write(address: u8, register: u8, value: u32) -> Self {
        Self {
            bytes: write_datagram(address, register | 0x80, value),
            len: WRITE,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or(&[])
    }

    /// Whether the driver answers it, with 8 bytes. A write gets no answer.
    pub fn is_read(&self) -> bool {
        self.len == READ
    }
}

/// An axis's settings as registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    ihold_irun: u32,
    chopconf: u32,
}

impl Settings {
    /// `current` in milliamps RMS, for a board with sense resistors of `sense` milliohms. `None`
    /// if the driver can't do it.
    pub fn new(current: u16, microsteps: u16, sense: u16) -> Option<Self> {
        if !microsteps.is_power_of_two() || microsteps > 256 {
            return None;
        }
        // Current = scale / 32 × full scale / (sense + 20 mΩ inside) / √2, from the data sheet.
        // Rounded down, so it's never more than was asked for.
        let scale = |full_scale_uv: u64| {
            let drop = u64::from(current) * (u64::from(sense) + 20);
            drop * 45_255 / 1_000 / full_scale_uv
        };
        // The low range has finer steps, so it's used when it reaches.
        let (scale, vsense) = match (scale(180_000), scale(325_000)) {
            (low @ 1..=32, _) => (low, CHOPCONF_VSENSE),
            (33.., high @ 1..=32) => (high, 0),
            _ => return None,
        };
        let scale = u32::try_from(scale - 1).ok()?;
        let mres = 8 - microsteps.trailing_zeros();
        Some(Self {
            // The same current at rest, so an axis holds as hard as it moves.
            ihold_irun: scale | scale << 8 | 1 << 16,
            chopconf: CHOPCONF_BITS | vsense | mres << 24,
        })
    }

    /// The writes that set a driver up. The last clears the record of its reset.
    fn writes(&self) -> [(u8, u32); 5] {
        [
            (GCONF, GCONF_BITS),
            (SLAVECONF, SLAVECONF_BITS),
            (IHOLD_IRUN, self.ihold_irun),
            (CHOPCONF, self.chopconf),
            (GSTAT, GSTAT_RESET | GSTAT_DRV_ERR),
        ]
    }
}

/// What a driver's status says that doesn't stop it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Warnings {
    /// Close to too hot.
    pub hot: bool,
    /// A coil may not be connected. It's often wrong at rest and at speed.
    pub open_load: bool,
}

/// What a driver's answer means for its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It reset or stopped answering, so its motor had no power.
    Lost,
    /// Too hot, or a short.
    Failed,
}

/// The next thing to do. The setup runs from `Count` to `Check`, and then `Gstat` and `Status`
/// repeat. The first round of those ends the setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Read the write counter before the first write.
    Count,
    /// Then, if the driver was well, see that it hasn't reset or failed. The writes clear the
    /// record of that. A reset from here on clears the counter, so it's still caught.
    Before,
    /// Do a write.
    Write(usize),
    /// See that the write counter went up by one.
    Counted(usize),
    /// Read a register back.
    Check(u8, u32),
    Gstat,
    Status,
}

/// One axis's driver.
#[derive(Clone, Copy, Debug)]
pub struct Driver {
    address: u8,
    settings: Option<Settings>,
    step: Step,
    /// The step whose request is on the wire.
    asked: Option<Step>,
    count: u8,
    misses: u8,
    /// How many times in a row the setup has had to start over.
    tries: u8,
    due: u64,
    ready: bool,
    /// It has been ready since its last trouble, so new trouble is news.
    well: bool,
    warnings: Warnings,
}

impl Driver {
    pub const fn new(address: u8) -> Self {
        Self {
            address,
            settings: None,
            step: Step::Count,
            asked: None,
            count: 0,
            misses: 0,
            tries: 0,
            due: 0,
            ready: false,
            well: false,
            warnings: Warnings {
                hot: false,
                open_load: false,
            },
        }
    }

    /// Whether the settings have been read back and the driver is well.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// Whether it's never been given settings, so it's never set up.
    pub fn is_unset(&self) -> bool {
        self.settings.is_none()
    }

    /// Sets it up again, because another driver lost the power they share.
    pub fn restart(&mut self) {
        self.well = false;
        self.set_up(0);
    }

    pub fn warnings(&self) -> Warnings {
        self.warnings
    }

    /// Sets the driver up with `settings`, unless it already is.
    pub fn set(&mut self, settings: Settings) {
        if self.settings != Some(settings) {
            self.settings = Some(settings);
            self.set_up(0);
        }
    }

    /// What to send now, if anything's due.
    pub fn request(&mut self, now: u64) -> Option<Request> {
        let settings = self.settings.filter(|_| now >= self.due)?;
        self.asked = Some(self.step);
        Some(match self.step {
            Step::Count | Step::Counted(_) => Request::read(self.address, IFCNT),
            Step::Write(index) => {
                let (register, value) = *settings.writes().get(index)?;
                Request::write(self.address, register, value)
            }
            Step::Check(register, _) => Request::read(self.address, register),
            Step::Before | Step::Gstat => Request::read(self.address, GSTAT),
            Step::Status => Request::read(self.address, DRV_STATUS),
        })
    }

    /// Takes the answer to the last request, or `None` if there wasn't one.
    pub fn answer(&mut self, now: u64, answer: Option<&[u8; WRITE]>) -> Option<Trouble> {
        // New settings start over, so an answer to the old ones means nothing.
        let step = self.asked.take()?;
        let settings = self.settings?;
        if let Step::Write(index) = step {
            self.step = Step::Counted(index);
            return None;
        }
        let register = match step {
            Step::Count | Step::Counted(_) => IFCNT,
            Step::Check(register, _) => register,
            Step::Before | Step::Gstat => GSTAT,
            Step::Status | Step::Write(_) => DRV_STATUS,
        };
        let Some(value) = answer.and_then(|answer| read_answer(answer, register)) else {
            return self.missed(now);
        };
        self.misses = 0;
        match step {
            Step::Count => {
                self.count = value as u8;
                self.step = if self.well {
                    Step::Before
                } else {
                    Step::Write(0)
                };
            }
            Step::Counted(index) if value as u8 == self.count.wrapping_add(1) => {
                self.count = value as u8;
                self.step = if index + 1 < settings.writes().len() {
                    Step::Write(index + 1)
                } else {
                    Step::Check(GCONF, GCONF_BITS)
                };
            }
            Step::Check(GCONF, wanted) if value == wanted => {
                self.step = Step::Check(CHOPCONF, settings.chopconf);
            }
            Step::Check(_, wanted) if value == wanted => self.step = Step::Gstat,
            Step::Before | Step::Gstat if value & (GSTAT_RESET | GSTAT_UV_CP) != 0 => {
                return self.trouble(now, Trouble::Lost);
            }
            Step::Before | Step::Gstat if value & GSTAT_DRV_ERR != 0 => {
                return self.trouble(now, Trouble::Failed);
            }
            Step::Before => self.step = Step::Write(0),
            Step::Gstat => self.step = Step::Status,
            Step::Status => {
                self.warnings = Warnings {
                    hot: value & STATUS_OTPW != 0,
                    open_load: value & STATUS_OPEN_LOAD != 0,
                };
                if value & STATUS_FAILED != 0 {
                    return self.trouble(now, Trouble::Failed);
                }
                self.ready = true;
                self.well = true;
                self.tries = 0;
                self.step = Step::Gstat;
                self.due = now + POLL_MS;
            }
            // It never got the write.
            Step::Counted(_) if value as u8 == self.count => return self.retry(now),
            // It has counted from 0 since.
            Step::Counted(_) => return self.trouble(now, Trouble::Lost),
            // A setting that reads back wrong.
            _ => return self.retry(now),
        }
        None
    }

    fn missed(&mut self, now: u64) -> Option<Trouble> {
        self.misses = self.misses.saturating_add(1);
        if self.misses >= MISSES {
            return self.trouble(now, Trouble::Lost);
        }
        if !self.ready {
            return self.retry(now);
        }
        self.due = now + POLL_MS;
        None
    }

    /// Starts the setup over. A driver that was well and won't take its settings has failed.
    fn retry(&mut self, now: u64) -> Option<Trouble> {
        self.tries = self.tries.saturating_add(1);
        if self.tries >= MISSES {
            return self.trouble(now, Trouble::Failed);
        }
        self.set_up(now + POLL_MS);
        None
    }

    /// Starts over, since the settings may be gone.
    fn trouble(&mut self, now: u64, trouble: Trouble) -> Option<Trouble> {
        let news = core::mem::take(&mut self.well);
        self.set_up(now + POLL_MS);
        news.then_some(trouble)
    }

    fn set_up(&mut self, due: u64) {
        self.step = Step::Count;
        self.asked = None;
        self.ready = false;
        self.due = due;
    }
}

/// A TMC2209 as its UART sees it, for the simulator and the test fixture.
#[derive(Clone, Copy, Debug)]
pub struct Chip {
    address: u8,
    gconf: u32,
    gstat: u32,
    count: u8,
    chopconf: u32,
    /// `DRV_STATUS`, to set as a test needs.
    pub status: u32,
    /// It ignores every write.
    pub stuck: bool,
}

impl Chip {
    /// Too hot, for [`Chip::status`].
    pub const TOO_HOT: u32 = 1 << 1;

    /// One that has just had its power turned on.
    pub const fn new(address: u8) -> Self {
        Self {
            address,
            gconf: 0,
            gstat: GSTAT_RESET,
            count: 0,
            chopconf: 0x1000_0053,
            status: 0,
            stuck: false,
        }
    }

    /// Takes what's on the wire, and returns the answer if there is one.
    pub fn receive(&mut self, bytes: &[u8]) -> Option<[u8; WRITE]> {
        let (crc, rest) = bytes.split_last()?;
        if crc8(rest) != *crc {
            return None;
        }
        match *rest {
            [SYNC, address, register] if address == self.address => {
                let value = match register {
                    GCONF => self.gconf,
                    GSTAT => self.gstat,
                    IFCNT => u32::from(self.count),
                    CHOPCONF => self.chopconf,
                    DRV_STATUS => self.status,
                    _ => 0,
                };
                Some(write_datagram(HOST, register, value))
            }
            [SYNC, address, register, a, b, c, d] if address == self.address && !self.stuck => {
                let value = u32::from_be_bytes([a, b, c, d]);
                match register & 0x7f {
                    GCONF => self.gconf = value,
                    GSTAT => self.gstat &= !value,
                    CHOPCONF => self.chopconf = value,
                    _ => {}
                }
                self.count = self.count.wrapping_add(1);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn settings() -> Settings {
        Settings::new(800, 16, 110).unwrap()
    }

    /// Runs the driver against the chip for `ms`, dropping the answers `lose` says to.
    fn run(
        driver: &mut Driver,
        chip: &mut Chip,
        from: u64,
        ms: u64,
        mut lose: impl FnMut() -> bool,
    ) -> Vec<Trouble> {
        let mut trouble = vec![];
        for now in from..from + ms {
            if let Some(request) = driver.request(now) {
                let answer = chip.receive(request.bytes()).filter(|_| !lose());
                trouble.extend(driver.answer(now, answer.as_ref()));
            }
        }
        trouble
    }

    #[test]
    fn matches_known_datagrams() {
        // Reading GCONF of driver 0 is the data sheet's own example for the CRC.
        assert_eq!(Request::read(0, GCONF).bytes(), [0x05, 0x00, 0x00, 0x48]);
        assert_eq!(read_answer(&write_datagram(HOST, GSTAT, 5), GSTAT), Some(5));
        assert_eq!(read_answer(&write_datagram(HOST, GSTAT, 5), GCONF), None);
    }

    #[test]
    fn never_sets_more_current_than_asked() {
        for current in 100..1_700 {
            let settings = Settings::new(current, 16, 110).unwrap();
            let scale = f64::from((settings.ihold_irun & 0x1f) + 1);
            let low = settings.chopconf & CHOPCONF_VSENSE != 0;
            let volts = if low { 0.180 } else { 0.325 };
            let amps = scale / 32.0 * volts / 0.130 / 2f64.sqrt();
            let asked = f64::from(current) / 1_000.0;
            assert!(
                amps <= asked + 0.0005 && amps > asked - 0.06,
                "{asked}: {amps}"
            );
        }
        assert_eq!(Settings::new(2_000, 16, 110), None);
        assert_eq!(Settings::new(0, 16, 110), None);
        assert_eq!(Settings::new(800, 3, 110), None);
        let mres = |microsteps| Settings::new(800, microsteps, 110).unwrap().chopconf >> 24 & 0xf;
        assert_eq!((mres(256), mres(16), mres(1)), (0, 4, 8));
    }

    #[test]
    fn is_ready_once_every_setting_reads_back() {
        let (mut driver, mut chip) = (Driver::new(2), Chip::new(2));
        assert_eq!(driver.request(0), None);
        driver.set(settings());
        assert_eq!(run(&mut driver, &mut chip, 0, 50, || false), []);
        assert!(driver.is_ready());
        assert_eq!(chip.chopconf, settings().chopconf);
        assert_eq!(chip.gstat, 0);
    }

    #[test]
    fn is_not_ready_if_a_setting_reads_back_wrong() {
        let (mut driver, mut chip) = (Driver::new(2), Chip::new(2));
        driver.set(settings());
        for now in 0..1_000 {
            let Some(request) = driver.request(now) else {
                continue;
            };
            let answer = chip.receive(request.bytes());
            chip.chopconf &= !(0xf << 24);
            driver.answer(now, answer.as_ref());
            assert!(!driver.is_ready());
        }
    }

    #[test]
    fn notices_a_reset_a_fault_and_silence() {
        let (mut driver, mut chip) = (Driver::new(0), Chip::new(0));
        driver.set(settings());
        run(&mut driver, &mut chip, 0, 50, || false);
        let mut one = 0;
        let lost = run(&mut driver, &mut chip, 50, 500, || {
            one += 1;
            one == 3 || one == 4
        });
        assert_eq!(lost, [], "two missed answers aren't lost power");
        assert!(driver.is_ready());

        chip = Chip::new(0);
        assert_eq!(
            run(&mut driver, &mut chip, 600, 110, || false),
            [Trouble::Lost]
        );
        run(&mut driver, &mut chip, 710, 200, || false);
        assert!(driver.is_ready());

        chip.status = Chip::TOO_HOT;
        assert_eq!(
            run(&mut driver, &mut chip, 910, 110, || false),
            [Trouble::Failed]
        );
        chip.status = STATUS_OTPW | STATUS_OPEN_LOAD;
        run(&mut driver, &mut chip, 1_020, 200, || false);
        assert!(driver.is_ready() && driver.warnings().hot && driver.warnings().open_load);

        let silent = run(&mut driver, &mut chip, 1_220, 400, || true);
        assert_eq!(silent, [Trouble::Lost], "it's only lost once");
        assert!(!driver.is_ready());
    }

    proptest! {
        #[test]
        fn a_changed_bit_is_never_an_answer(value: u32, bit in 0usize..64) {
            let mut answer = write_datagram(HOST, DRV_STATUS, value);
            answer[bit / 8] ^= 1 << (bit % 8);
            prop_assert_eq!(read_answer(&answer, DRV_STATUS), None);
        }
    }
}
