// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The step generator's program, the words that feed it, and the count of the steps it made.
//!
//! The firmware runs the program on a PIO state machine per axis. It's here so the tests can run
//! the same instructions and check the count at every cycle a stop can land on.

/// The RP2040's system clock, which the program runs at undivided.
pub const CLOCK_HZ: u32 = 125_000_000;

/// The fastest an axis steps.
pub const MAX_SPS: u32 = 50_000;

/// The slowest rate a [`StepWord`]'s interval can hold.
pub const MIN_SPS: u32 = 4;

/// How many words the FIFO holds, joined.
pub const FIFO_WORDS: usize = 8;

/// The most one word of more than one step lasts: 0.5 ms.
const WORD_CYCLES: u32 = CLOCK_HZ / 2_000;

/// The most the FIFO and the word being stepped hold: 5 ms.
const QUEUE_CYCLES: u32 = CLOCK_HZ / 200;

/// The cycles of a step that aren't in its two delay loops.
const STEP_OVERHEAD: u32 = 6;

/// The size of [`program`].
pub const PROGRAM_SIZE: usize = 10;

/// The step program. The step pin is its side-set pin.
///
/// Before each step it checks its `jmp pin`, and stops for good if that's high. An axis with no
/// pin to check watches its own step pin, which is always low there.
pub fn program() -> pio::Program<PROGRAM_SIZE> {
    let program = pio::pio_asm!(
        ".side_set 1",
        ".wrap_target",
        "    pull block      side 0", // 0: waits here with the pin low when it isn't fed
        "    out x, 8        side 0", // 1: steps, less one
        "    out isr, 24     side 0", // 2: each half's delay
        "step:",
        "    jmp pin tripped side 0", // 3
        "    mov y, isr      side 1", // 4: the step
        "high:",
        "    jmp y-- high    side 1", // 5
        "    mov y, isr      side 0", // 6
        "low:",
        "    jmp y-- low     side 0", // 7
        "    jmp x-- step    side 0", // 8
        ".wrap",
        "tripped:",
        "    jmp tripped     side 0", // 9
        options(max_program_size = 10)
    );
    program.program
}

/// A FIFO word: 1 to 256 steps, all at one interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepWord(u32);

impl StepWord {
    /// The next word of a move at `sps` with `left` steps to go. `None` if there are none, or the
    /// rate is out of range.
    pub fn at_rate(sps: u32, left: u32) -> Option<Self> {
        Self::new(sps, Self::steps_at(sps).min(left))
    }

    /// `count` steps at `sps`. `None` if either is out of range.
    pub fn new(sps: u32, count: u32) -> Option<Self> {
        if !(1..=256).contains(&count) || !(MIN_SPS..=MAX_SPS).contains(&sps) {
            return None;
        }
        let delay = (CLOCK_HZ / sps - STEP_OVERHEAD) / 2;
        Some(Self(delay << 8 | (count - 1)))
    }

    /// The steps that fit in one word at `sps`: 0.5 ms of them, or one if it's slower.
    pub fn steps_at(sps: u32) -> u32 {
        (WORD_CYCLES / (CLOCK_HZ / sps.clamp(1, CLOCK_HZ))).clamp(1, 256)
    }

    /// The word as the program takes it.
    pub fn bits(self) -> u32 {
        self.0
    }

    /// How many steps it makes.
    pub fn count(self) -> u32 {
        (self.0 & 0xff) + 1
    }

    /// How long its steps take, in clock cycles.
    pub fn cycles(self) -> u32 {
        self.count() * self.period()
    }

    /// How long one of its steps takes, in clock cycles.
    pub fn period(self) -> u32 {
        2 * (self.0 >> 8) + STEP_OVERHEAD
    }
}

/// Where the program was when its state machine stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// Words still in the FIFO.
    pub level: usize,
    /// The next instruction, counted from the program's first.
    pub pc: u8,
    /// The X register.
    pub x: u32,
}

/// The words a move most recently put in the FIFO, kept to count the ones that never became
/// steps. Each move starts with a new one.
#[derive(Debug)]
pub struct StepQueue {
    // The FIFO's words and the one being stepped fit in 9. 16 makes the index a mask.
    words: [StepWord; 16],
    next: usize,
}

impl StepQueue {
    pub const fn new() -> Self {
        Self {
            words: [StepWord(0); 16],
            next: 0,
        }
    }

    /// Whether the FIFO, with `level` words in it, has room for `word` under the 5 ms cap. An
    /// empty one always does, since a slow step can be longer than the cap.
    pub fn has_room(&self, level: usize, word: StepWord) -> bool {
        let queued: u32 = self.newest(level + 1).map(StepWord::cycles).sum();
        level == 0 || (level < FIFO_WORDS && queued + word.cycles() <= QUEUE_CYCLES)
    }

    /// Records a word put in the FIFO.
    pub fn push(&mut self, word: StepWord) {
        self.words[self.next % 16] = word;
        self.next = (self.next + 1) % 16;
    }

    /// The steps in the recorded words that the program hadn't made when it stopped.
    pub fn unmade(&self, at: Stopped) -> u32 {
        let current = match at.pc {
            0 => 0,
            1 => self.newest(at.level + 1).last().map_or(0, StepWord::count),
            2..=4 | 9 => at.x + 1,
            _ => at.x,
        };
        current + self.waiting(at.level)
    }

    /// The steps in the FIFO's words, with `level` of them in it.
    pub fn waiting(&self, level: usize) -> u32 {
        self.newest(level).map(StepWord::count).sum()
    }

    /// Whether the word being stepped, or one of the `level` behind it, is quicker than `word`.
    pub fn outruns(&self, level: usize, word: StepWord) -> bool {
        self.newest(level + 1)
            .any(|queued| queued != StepWord(0) && queued.period() < word.period())
    }

    /// The last `n` words, newest first.
    fn newest(&self, n: usize) -> impl Iterator<Item = StepWord> + '_ {
        (1..=n.min(FIFO_WORDS + 1)).map(|back| self.words[(self.next + 16 - back) % 16])
    }
}

impl Default for StepQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::VecDeque;

    /// Enough of a PIO state machine to run [`program`], one instruction a cycle.
    struct Sm {
        code: Vec<u16>,
        wrap: pio::Wrap,
        fifo: VecDeque<u32>,
        pc: u8,
        x: u32,
        y: u32,
        isr: u32,
        osr: u32,
        step: bool,
        guard: bool,
        steps: u32,
        rises: Vec<u32>,
        falls: Vec<u32>,
        cycle: u32,
    }

    impl Sm {
        fn new() -> Self {
            let program = program();
            Self {
                code: program.code.to_vec(),
                wrap: program.wrap,
                fifo: VecDeque::new(),
                pc: 0,
                x: 0,
                y: 0,
                isr: 0,
                osr: 0,
                step: false,
                guard: false,
                steps: 0,
                rises: vec![],
                falls: vec![],
                cycle: 0,
            }
        }

        fn tick(&mut self) {
            let op = self.code[usize::from(self.pc)];
            let side = op & 0x1000 != 0;
            if side && !self.step {
                self.steps += 1;
                self.rises.push(self.cycle);
            }
            if !side && self.step {
                self.falls.push(self.cycle);
            }
            self.step = side;
            self.cycle += 1;
            let mut next = if self.pc == self.wrap.source {
                self.wrap.target
            } else {
                self.pc + 1
            };
            match op >> 13 {
                0b000 => {
                    let taken = match op >> 5 & 7 {
                        0 => true,
                        2 => {
                            self.x = self.x.wrapping_sub(1);
                            self.x != u32::MAX
                        }
                        4 => {
                            self.y = self.y.wrapping_sub(1);
                            self.y != u32::MAX
                        }
                        6 => self.guard,
                        condition => panic!("jmp condition {condition}"),
                    };
                    if taken {
                        next = (op & 0x1f) as u8;
                    }
                }
                0b011 => {
                    let bits = u32::from(op & 0x1f);
                    let value = self.osr & ((1 << bits) - 1);
                    self.osr >>= bits;
                    match op >> 5 & 7 {
                        1 => self.x = value,
                        6 => self.isr = value,
                        to => panic!("out to {to}"),
                    }
                }
                0b100 => {
                    assert_eq!(op & 0xe0, 0xa0, "only pull block");
                    match self.fifo.pop_front() {
                        Some(word) => self.osr = word,
                        None => next = self.pc,
                    }
                }
                0b101 => {
                    assert_eq!(op & 0xff, 0x46, "only mov y, isr");
                    self.y = self.isr;
                }
                other => panic!("instruction {other}"),
            }
            self.pc = next;
        }

        fn stopped(&self) -> Stopped {
            Stopped {
                level: self.fifo.len(),
                pc: self.pc,
                x: self.x,
            }
        }
    }

    /// Feeds a move as the firmware does and checks the count after every cycle.
    fn check_every_cycle(words: &[StepWord], guard_at: Option<u32>) -> Sm {
        let mut sm = Sm::new();
        let mut queue = StepQueue::new();
        let mut words = words.iter();
        let mut pushed = 0;
        loop {
            while sm.fifo.len() < FIFO_WORDS {
                let Some(word) = words.next() else { break };
                sm.fifo.push_back(word.bits());
                queue.push(*word);
                pushed += word.count();
            }
            assert_eq!(
                pushed - queue.unmade(sm.stopped()),
                sm.steps,
                "cycle {}",
                sm.cycle
            );
            if (sm.pc == 0 && sm.fifo.is_empty()) || sm.pc == 9 {
                return sm;
            }
            sm.guard = guard_at.is_some_and(|at| sm.cycle >= at);
            sm.tick();
        }
    }

    #[test]
    fn steps_at_the_rate_asked_for() {
        for sps in [MIN_SPS, 199, 1_000, 48_000, MAX_SPS] {
            let word = StepWord::at_rate(sps, 1).unwrap();
            let period = word.cycles();
            assert!(CLOCK_HZ / sps - period < 2, "{sps} sps is {period} cycles");
        }
        let sm = check_every_cycle(&[StepWord::at_rate(MAX_SPS, 3).unwrap()], None);
        assert_eq!(sm.rises[1] - sm.rises[0], CLOCK_HZ / MAX_SPS);
        assert_eq!(sm.falls[0] - sm.rises[0], CLOCK_HZ / MAX_SPS / 2 - 1);
    }

    #[test]
    fn refuses_a_rate_it_cannot_make() {
        assert_eq!(StepWord::at_rate(MIN_SPS - 1, 1), None);
        assert_eq!(StepWord::at_rate(MAX_SPS + 1, 1), None);
        assert_eq!(StepWord::at_rate(MAX_SPS, 0), None);
    }

    #[test]
    fn queues_no_more_than_5_ms_or_one_step() {
        for sps in MIN_SPS..=MAX_SPS {
            let word = StepWord::at_rate(sps, u32::MAX).unwrap();
            let mut queue = StepQueue::new();
            let mut fill = |level: &mut u32| {
                while queue.has_room(*level as usize, word) {
                    queue.push(word);
                    *level += 1;
                }
            };
            let mut level = 0;
            fill(&mut level);
            assert!((1..=FIFO_WORDS as u32).contains(&level));
            for _ in 0..20 {
                level -= 1; // This one is being stepped.
                fill(&mut level);
                let one_step = word.count() == 1 && level == 1;
                let queued = (level + 1) * word.cycles();
                assert!(
                    queued <= CLOCK_HZ / 200 || one_step,
                    "{sps} sps queues {level}"
                );
            }
        }
    }

    #[test]
    fn the_guard_pin_lets_no_step_start_after_it() {
        let word = StepWord::at_rate(MAX_SPS, 5).unwrap();
        for at in 0..word.cycles() {
            let sm = check_every_cycle(&[word], Some(at));
            assert!(sm.rises.iter().all(|rise| *rise <= at + 1), "guard at {at}");
        }
    }

    prop_compose! {
        fn any_word()(count in 1u32..=256, delay in 0u32..6) -> StepWord {
            StepWord(delay << 8 | (count - 1))
        }
    }

    proptest! {
        #[test]
        fn counts_right_wherever_it_stops(
            words in proptest::collection::vec(any_word(), 1..24),
            guard_at in proptest::option::of(0u32..20_000),
        ) {
            let total: u32 = words.iter().map(|word| word.count()).sum();
            let sm = check_every_cycle(&words, guard_at);
            prop_assert!(guard_at.is_some() || sm.steps == total);
        }
    }
}
