// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Times every step of a move, to check its ramp against the plan.

use embassy_rp::dma::Channel;
use embassy_rp::pac;
use embassy_rp::peripherals::PIO0;
use embassy_rp::pio::program::pio_asm;
use embassy_rp::pio::{Common, Config, FifoJoin, StateMachine};
use embassy_time::{Duration, with_timeout};
use static_cell::StaticCell;

/// The most steps it can time.
pub const MOST: usize = 4_096;

/// The longest it waits for them all.
const LONGEST: Duration = Duration::from_secs(5);

pub struct Periods {
    sm: StateMachine<'static, PIO0, 1>,
    config: Config<'static, PIO0>,
    channel: Channel<'static>,
    counts: &'static mut [u32; MOST],
}

impl Periods {
    pub fn new(
        common: &mut Common<'static, PIO0>,
        sm: StateMachine<'static, PIO0, 1>,
        channel: Channel<'static>,
    ) -> Self {
        static COUNTS: StaticCell<[u32; MOST]> = StaticCell::new();

        // X counts down once every 2 cycles, high or low, from one rise to the next. The other 4
        // cycles are the same every time.
        let program = common.load_program(
            &pio_asm!(
                ".wrap_target",
                "    mov x, ~null",
                "high:",
                "    jmp x-- held",
                "held:",
                "    jmp pin high",
                "low:",
                "    jmp pin rise",
                "    jmp x-- low",
                "rise:",
                "    mov isr, ~x",
                "    push noblock",
                ".wrap"
            )
            .program,
        );
        let mut config = Config::default();
        config.use_program(&program, &[]);
        config.fifo_join = FifoJoin::RxOnly;
        Self {
            sm,
            config,
            channel,
            counts: COUNTS.init([0; MOST]),
        }
    }

    /// Times the next `steps` rises on `pin`. `false` if they didn't all come.
    pub async fn record(&mut self, pin: u8, steps: usize) -> bool {
        let Some(counts) = self.counts.get_mut(..steps) else {
            return false;
        };
        self.sm.set_enable(false);
        self.sm.set_config(&self.config);
        pac::PIO0.sm(1).execctrl().modify(|w| w.set_jmp_pin(pin));
        self.sm.clear_fifos();
        self.sm.restart();
        self.sm.set_enable(true);
        let transfer = self.sm.rx().dma_pull(&mut self.channel, counts, false);
        let all = with_timeout(LONGEST, transfer).await.is_ok();
        self.sm.set_enable(false);
        all
    }

    /// The clock cycles from each rise to the next, from the `from`th on. The first is from when
    /// it started waiting.
    pub fn from(&self, from: usize) -> impl Iterator<Item = u32> {
        self.counts.iter().skip(from).map(|count| 2 * count + 4)
    }
}
