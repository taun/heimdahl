// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Samples the step and switch lines together, so a step and a trip are timed by one clock and
//! through the same input synchronizers.

use embassy_rp::dma::Channel;
use embassy_rp::gpio::{Level, Output};
use embassy_rp::pac;
use embassy_rp::peripherals::PIO0;
use embassy_rp::pio::program::pio_asm;
use embassy_rp::pio::{Config, FifoJoin, Pio, ShiftConfig, ShiftDirection, StateMachine};
use embassy_time::{Duration, block_for};
use heimdahl::board::AXES;
use static_cell::StaticCell;

/// The clock divider that makes a sample 40 ns, at 125 MHz.
const DIVIDER: u8 = 5;
const SAMPLE_NS: u32 = 40;

/// 200 µs, at two samples a word.
const WORDS: usize = 2_500;

/// The longest a trip can wait.
pub const MAX_DELAY_US: u64 = 40;

/// How long a capture runs before a trip's wait starts, to see the switch closed.
const LEAD: Duration = Duration::from_micros(2);

/// How long the steps are watched after a trip. Even the latest trip's ends inside the capture.
const WATCH_US: u32 = 100;

/// Samples to skip: the FIFO fills and waits between captures, so it starts with old ones.
const STALE: usize = 32;

pub struct Capture {
    sm: StateMachine<'static, PIO0, 0>,
    channel: Channel<'static>,
    samples: &'static mut [u32; WORDS],
}

/// A switch to open.
pub struct Trip {
    pub pin: usize,
    /// The level its line has when it's open.
    pub level: Level,
    pub delay_us: u64,
}

/// The steps an axis started after a trip.
#[derive(Clone, Copy, Default)]
pub struct Late {
    pub steps: u32,
    /// How long after the trip the last one started, or 0 if there were none.
    pub last_ns: u32,
}

impl Capture {
    /// Samples pins 0 to 15. It only reads them, so they can belong to anything.
    pub fn new(pio: Pio<'static, PIO0>, channel: Channel<'static>) -> Self {
        static SAMPLES: StaticCell<[u32; WORDS]> = StaticCell::new();

        let Pio {
            mut common,
            mut sm0,
            ..
        } = pio;
        let program = common.load_program(&pio_asm!("in pins, 16").program);
        let mut config = Config::default();
        config.use_program(&program, &[]);
        config.fifo_join = FifoJoin::RxOnly;
        config.shift_in = ShiftConfig {
            auto_fill: true,
            threshold: 32,
            direction: ShiftDirection::Right,
        };
        config.clock_divider = DIVIDER.into();
        sm0.set_config(&config);
        sm0.set_enable(true);
        core::mem::forget(common);
        Self {
            sm: sm0,
            channel,
            samples: SAMPLES.init([0; WORDS]),
        }
    }

    /// Opens `switch` and reports each axis's steps after it, or why it can't.
    pub async fn trip(
        &mut self,
        switch: &mut Output<'static>,
        trip: Trip,
    ) -> Result<[Late; AXES], &'static str> {
        let sampling = self
            .sm
            .rx()
            .dma_pull(&mut self.channel, self.samples, false);
        block_for(LEAD);
        // Set if the FIFO fills, as it does between captures. In one, that loses samples, and
        // every time after it reads short.
        pac::PIO0.fdebug().write(|w| w.set_rxstall(1));
        block_for(Duration::from_micros(trip.delay_us));
        switch.set_level(trip.level);
        block_for(Duration::from_micros(WATCH_US.into()));
        let overrun = pac::PIO0.fdebug().read().rxstall() & 1 != 0;
        sampling.await;
        if overrun {
            return Err("overrun");
        }

        let mut samples = self
            .samples
            .iter()
            .flat_map(|word| [*word as u16, (*word >> 16) as u16])
            .skip(STALE);
        let open = |sample: &u16| Level::from(sample >> trip.pin & 1 != 0) == trip.level;
        let mut before = samples
            .next()
            .filter(|sample| !open(sample))
            .ok_or("already_open")?;
        let mut late = [Late::default(); AXES];
        let mut ns = None;
        for sample in samples {
            if open(&sample) && ns.is_none() {
                ns = Some(0);
            }
            if let Some(ns) = &mut ns {
                for (axis, late) in late.iter_mut().enumerate() {
                    if sample & !before & 1 << axis != 0 {
                        late.steps += 1;
                        late.last_ns = *ns;
                    }
                }
                *ns += SAMPLE_NS;
                if *ns >= WATCH_US * 1_000 {
                    return Ok(late);
                }
            }
            before = sample;
        }
        Err("no_trip")
    }
}
