// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Each of the spec's rules, on a simulated board.

mod common;

use common::*;
use heimdahl_core::config::Direction;
use heimdahl_core::machine::State;
use heimdahl_core::report;
use heimdahl_core::step::CLOCK_HZ;
use heimdahl_core::tmc2209::Chip;
use heimdahl_sim::{AXES, Switch};

#[test]
fn starts_safe() {
    let mut bench = Bench::new();
    let (_, hello) = bench.send("hello");
    assert_eq!(
        hello,
        "ok protocol=1 firmware=0.1.0 board=sim axes=4 \
         inputs=x_stop,y_stop,z_stop,e0_stop,probe,th0 reset=power_on"
    );
    assert_eq!(
        bench.send("status").1,
        "ok state=disabled,disabled,disabled,disabled pos=0,0,0,0 homed=0,0,0,0 \
         faults=-,-,-,- warnings=-,-,-,- open=-"
    );
    bench.refused("move 0 by=1", "disabled");
    bench.refused("enable 0", "not_configured");
    assert_eq!(bench.sim.send("what"), "0 err bad_line");
}

#[test]
fn enable_waits_for_the_driver_to_read_back() {
    let mut bench = Bench::new();
    bench.sim.board.power(false);
    bench.ok("config 0 current=800 microsteps=16 start=1000 top=20000 accel=100000");
    bench.run(1_000);
    bench.refused("enable 0", "driver");
    bench.sim.board.power(true);
    bench.run(200);
    bench.ok("enable 0");
    bench.refused("config 0 microsteps=8", "busy");
    bench.refused("config 0 reverse=1", "busy");
    bench.refused("config 0 current=9000", "bad_arg");
    bench.refused("input x_stop role=estop", "busy");
    bench.refused("watchdog ms=500", "busy");
    bench.ok("config 0 current=600");
}

#[test]
fn a_config_is_all_or_nothing() {
    let mut bench = Bench::configured();
    bench.refused("config 0 unhomed_max=100000 top=60000", "bad_arg");
    bench.ok("enable 0");
    bench.refused("move 0 by=401", "not_homed");
    bench.refused("config 0 start=20001", "bad_arg");
    bench.refused("config 0 min=5 max=4", "bad_arg");
}

#[test]
fn homes_moves_and_keeps_to_its_soft_limits() {
    let mut bench = Bench::homed();
    let number = bench.ok("move 0 to=10000");
    assert_eq!(bench.state(0), State::Moving);
    bench.refused("move 0 to=0", "busy");
    bench.wait();
    bench.ended(number, 0, "done", 10_000);
    bench.refused("move 0 to=10001", "soft_limit");
    bench.refused("move 0 by=-10001", "soft_limit");
    bench.refused("move 0 by=2147483647", "soft_limit");
    bench.refused("move 0 to=0 sps=20001", "too_fast");
    bench.refused("move 0 to=0 accel=100001", "too_fast");
    bench.refused("move 0 to=0 sps=3", "bad_arg");
    // Homing sets 0 at 200 steps off the switch, which is at -2000.
    assert_eq!(bench.sim.board.place(0), 10_000 - 1_800);
    let number = bench.ok("move 0 to=10000");
    bench.ended(number, 0, "done", 10_000);
}

#[test]
fn unhomed_it_only_creeps() {
    let mut bench = Bench::enabled();
    bench.refused("move 0 by=401", "not_homed");
    bench.refused("move 0 by=400 sps=1001", "not_homed");
    bench.refused("probe 2 to=10 sps=500", "not_homed");
    let number = bench.ok("move 0 by=400");
    bench.wait();
    bench.ended(number, 0, "done", 400);
}

/// Whether an axis homes no faster than its start speed, as far as the first seek.
fn homes_slowly(bench: &mut Bench) -> bool {
    bench.sim.board.steps = Some(vec![]);
    bench.ok("home 0");
    bench.run(400);
    let steps = bench.sim.board.steps.take().unwrap();
    let mut gaps = steps.windows(2).map(|pair| pair[1].at - pair[0].at);
    gaps.all(|gap| gap + 2 >= u64::from(CLOCK_HZ / START))
}

#[test]
fn the_first_homing_is_slow_all_the_way() {
    let mut bench = Bench::enabled();
    assert!(homes_slowly(&mut bench), "after a reset");
    bench.wait();
    assert!(!homes_slowly(&mut bench), "once it's been home");
    bench.wait();
    for change in ["microsteps=8", "reverse=1"] {
        bench.ok("disable 0");
        bench.ok(&format!("config 0 {change}"));
        bench.run(200);
        bench.ok("enable 0");
        assert!(homes_slowly(&mut bench), "after {change}");
        bench.wait();
    }
}

#[test]
fn homing_starts_on_the_switch_if_it_has_to() {
    let mut bench = Bench::enabled();
    bench.sim.board.place_switch(Switch {
        input: X_STOP,
        axis: 0,
        end: Direction::Minus,
        at: 50,
    });
    bench.refused("move 0 by=-1", "tripped");
    let number = bench.ok("home 0");
    bench.wait();
    bench.ended(number, 0, "done", 0);
    assert_eq!(bench.sim.board.place(0), 250);

    // A limit it finds any other time is a fault, and homing has to wait for it to clear.
    bench.ok("config 0 min=-5000");
    let number = bench.ok("move 0 to=-3000");
    bench.wait();
    bench.ended(number, 0, "fault", -200);
    bench.saw("! fault axis=0 faults=limit inputs=x_stop");
    bench.refused("home 0", "faulted");
    // It can be let go and backed off by hand, or enabled again and backed off.
    bench.ok("disable 0");
    bench.ok("enable 0");
    bench.refused("move 0 by=-1", "faulted");
    bench.ok("move 0 by=100");
    bench.wait();
    bench.run(60);
    bench.ok("clear 0");
    bench.ok("home 0");
}

#[test]
fn a_limit_halts_unhomes_and_stops_the_rest() {
    let mut bench = Bench::homed();
    let on_1 = bench.ok("move 1 to=10000");
    let on_3 = bench.ok("move 3 by=400");
    bench.ok("move 0 to=5000");
    bench.run(200);
    bench.sim.board.hold(PROBE, true);
    bench.run(1);
    assert_eq!(bench.state(0), State::Moving, "that guards another axis");
    bench.sim.board.hold(PROBE, false);
    let on_2 = bench.ok("move 2 to=3000");
    bench.run(100);
    bench.sim.board.hold(PROBE, true);
    let place = bench.sim.board.place(2);
    bench.wait();
    assert_eq!(bench.sim.board.place(2), place, "no step after the trip");
    bench.saw("! fault axis=2 faults=limit inputs=probe");
    let at = bench.position(2);
    bench.ended(on_2, 2, "fault", at);
    for (number, axis) in [(on_1, 1), (on_3, 3)] {
        let at = bench.position(axis);
        bench.ended(number, axis, "stopped", at);
    }
    assert!(bench.is_homed(1) && !bench.is_homed(2));

    // Only away, and only creeping, until it's let go.
    bench.refused("move 2 by=1", "faulted");
    bench.refused("move 2 by=-401", "faulted");
    bench.refused("move 2 by=-10 sps=1001", "faulted");
    bench.refused("home 2", "faulted");
    bench.refused("config 2 top=10000", "faulted");
    bench.refused("bootloader", "faulted");
    bench.refused("clear 2", "tripped");
    let number = bench.ok("move 2 by=-300");
    bench.wait();
    bench.ended(number, 2, "done", at - 300);
    bench.sim.board.hold(PROBE, false);
    bench.run(49);
    bench.refused("clear 2", "tripped");
    bench.run(2);
    bench.ok("clear 2");
    assert_eq!(bench.state(2), State::Idle);
}

#[test]
fn with_a_fault_anywhere_every_axis_only_creeps() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=300");
    bench.wait();
    bench.ok("move 2 to=1000");
    bench.run(50);
    bench.sim.board.hold(PROBE, true);
    // These were on their way before the host could hear of it.
    for line in [
        "move 0 to=5000",
        "move 0 by=401",
        "move 0 by=10 sps=1001",
        "move 3 by=401",
        "home 0",
        "home 1",
    ] {
        bench.refused(line, "faulted");
    }
    bench.refused("move 0 by=-301", "soft_limit");
    bench.sim.board.steps = Some(vec![]);
    let number = bench.ok("move 0 by=400");
    bench.wait();
    bench.ended(number, 0, "done", 700);
    let steps = bench.sim.board.steps.take().unwrap();
    let gaps = steps.windows(2).map(|pair| pair[1].at - pair[0].at);
    assert!(gaps.min().unwrap() + 2 >= u64::from(CLOCK_HZ / START));

    // A disabled axis's fault counts too, and clearing it lets the rest go.
    bench.ok("disable 2");
    bench.refused("move 0 to=5000", "faulted");
    bench.sim.board.hold(PROBE, false);
    bench.run(60);
    bench.ok("clear 2");
    bench.ok("move 0 to=5000");
}

#[test]
fn outside_its_limits_an_axis_can_creep_back_with_a_fault_elsewhere() {
    for (limits, back) in [("min=2500", 1), ("max=1500", -1)] {
        let mut bench = Bench::homed();
        bench.ok("move 0 to=2000");
        bench.wait();
        bench.ok(&format!("config 0 {limits}"));
        bench.refused(&format!("move 0 by={}", 100 * back), "soft_limit");
        bench.ok("move 2 by=100");
        bench.sim.board.hold(PROBE, true);
        bench.run(30);
        bench.refused(&format!("move 0 by={}", -back), "soft_limit");
        bench.ok(&format!("move 0 by={}", 400 * back));
        bench.wait();
        bench.ok(&format!("move 0 by={}", 100 * back));
        bench.wait();
        assert_eq!(bench.position(0), 2_000 + 500 * back);
        bench.refused(&format!("move 0 by={}", -back), "soft_limit");
    }
}

#[test]
fn a_fault_left_on_the_others_keeps_a_cleared_axis_slow() {
    for cause in ["estop", "power_lost", "feed_dry"] {
        let mut bench = Bench::homed();
        match cause {
            "estop" => {
                bench.sim.board.hold(TH0, true);
                bench.run(1);
                bench.sim.board.hold(TH0, false);
            }
            "power_lost" => {
                bench.sim.board.power(false);
                bench.run(500);
                bench.sim.board.power(true);
            }
            _ => {
                bench.ok("move 1 to=10000");
                bench.run(100);
                bench.sim.board.run(20 * heimdahl_sim::CYCLES_PER_MS);
            }
        }
        bench.run(500);
        let latched = format!("faults={cause} ");
        assert!(bench.events.iter().any(|event| event.contains(&latched)));
        bench.ok("clear 0");
        bench.ok("enable 0");
        bench.refused("home 0", "faulted");
        bench.refused("move 0 by=401", "faulted");
        bench.ok("move 0 by=10");
    }
}

#[test]
fn a_fault_elsewhere_stops_a_probe_move_from_starting() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=1000");
    bench.run(50);
    bench.sim.board.chip(0).status = Chip::TOO_HOT;
    bench.run(300);
    bench.refused("probe 2 to=100 sps=500", "faulted");
    // A driver that stays hot keeps the rest slow, but not still.
    bench.refused("clear 0", "faulted");
    bench.ok("move 2 by=100");
}

#[test]
fn a_move_toward_an_open_switch_never_starts() {
    let mut bench = Bench::homed();
    bench.sim.board.hold(E0_STOP, true);
    bench.run(5);
    bench.sim.board.steps = Some(vec![]);
    bench.refused("move 2 by=100", "tripped");
    bench.refused("probe 2 to=100 sps=500", "tripped");
    bench.run(50);
    assert_eq!(bench.sim.board.steps, Some(vec![]));
    assert_eq!(bench.position(2), 0);
    assert!(bench.is_homed(2));
}

#[test]
fn a_probe_move_ends_where_it_touches() {
    let mut bench = Bench::homed();
    let number = bench.ok("move 2 to=6000");
    bench.wait();
    bench.ended(number, 2, "done", 6_000);
    bench.refused("probe 2 to=7000 sps=1001", "too_fast");
    bench.refused("probe 2 to=7501 sps=1000", "probe_max");
    bench.refused("probe 2 to=5000 sps=1000", "not_configured");
    let number = bench.ok("probe 2 to=7500 sps=1000");
    assert_eq!(bench.state(2), State::Probing);
    bench.wait();
    // It's 6800 steps from the switch at the low end to the probe.
    bench.ended(number, 2, "tripped", 6_800);
    assert!(bench.is_homed(2));
    assert!(bench.events.is_empty(), "{:?}", bench.events);

    let number = bench.ok("move 2 to=6000");
    bench.wait();
    bench.ended(number, 2, "done", 6_000);
    let number = bench.ok("probe 2 to=6500 sps=1000");
    bench.wait();
    bench.ended(number, 2, "reached", 6_500);
    // Outside a probe move, a touch is a fault.
    let number = bench.ok("move 2 to=7300");
    bench.wait();
    bench.ended(number, 2, "fault", 6_800);
    bench.saw("! fault axis=2 faults=probe inputs=e0_stop");
}

#[test]
fn the_guard_still_faults_a_probe_move() {
    let mut bench = Bench::homed();
    bench.ok("move 2 to=6000");
    bench.wait();
    bench.ok("probe 2 to=6700 sps=1000");
    bench.run(100);
    bench.sim.board.hold(PROBE, true);
    bench.sim.board.hold(E0_STOP, true);
    bench.run(1);
    bench.saw("! fault axis=2 faults=limit inputs=probe");
    assert_eq!(bench.state(2), State::Stopping, "until it's rested");
    bench.run(REST_MS);
    assert_eq!(bench.state(2), State::Fault);
}

#[test]
fn homing_fails_if_the_switch_is_not_there() {
    let mut bench = Bench::enabled();
    bench.ok("config 0 home_travel=500");
    let number = bench.ok("home 0");
    bench.wait();
    bench.ended(number, 0, "fault", -500);
    bench.saw("! fault axis=0 faults=home_failed inputs=-");
    bench.refused("move 0 by=1", "faulted");
    bench.ok("clear 0");

    bench.ok("config 0 home_travel=6000");
    bench.ok("home 0");
    bench.run(1_600);
    // It stays pressed when the axis backs off.
    bench.sim.board.hold(X_STOP, true);
    bench.wait();
    bench.saw("! fault axis=0 faults=home_failed inputs=-");
    bench.sim.board.hold(X_STOP, false);
    bench.ok("clear 0");
    bench.refused("home 3", "not_configured");
}

#[test]
fn the_estop_drops_everything_even_at_rest() {
    let mut bench = Bench::homed();
    let number = bench.ok("move 0 to=5000");
    bench.run(100);
    bench.sim.board.hold(TH0, true);
    bench.sim.board.hold(TH0, false);
    bench.run(1);
    bench.run(REST_MS);
    let at = bench.position(0);
    bench.ended(number, 0, "fault", at);
    for axis in 0..AXES {
        bench.saw(&format!("! fault axis={axis} faults=estop inputs=th0"));
        assert!(!bench.sim.board.is_enabled(axis) && !bench.is_homed(axis));
    }
    bench.refused("enable 0", "faulted");
    bench.refused("clear all", "tripped");
    bench.run(60);
    bench.ok("clear all");
    bench.ok("enable 0");
    bench.sim.board.hold(TH0, true);
    bench.run(1);
    bench.saw("! fault axis=0 faults=estop inputs=th0");
}

#[test]
fn stop_ramps_and_halt_does_not() {
    let mut bench = Bench::homed();
    let number = bench.ok("move 0 to=10000");
    bench.run(300);
    let before = bench.sim.board.place(0);
    bench.ok("stop 0");
    assert_eq!(bench.state(0), State::Stopping);
    bench.wait();
    let at = bench.position(0);
    bench.ended(number, 0, "stopped", at);
    let ramp = bench.sim.board.place(0) - before;
    assert!((1_990..2_110).contains(&ramp), "{ramp} steps to stop");
    assert!(bench.is_homed(0));

    let number = bench.ok("move 0 to=0");
    bench.run(100);
    let before = bench.sim.board.place(0);
    bench.ok("halt all");
    bench.refused("move 0 to=0", "busy");
    bench.run(REST_MS);
    let at = bench.position(0);
    bench.ended(number, 0, "halted", at);
    bench.run(10);
    assert_eq!(bench.sim.board.place(0), before);
    assert!(!bench.is_homed(0), "it was fast enough to lose steps");

    bench.ok("move 1 to=5000 sps=1000");
    bench.run(100);
    bench.ok("halt 1");
    assert!(bench.is_homed(1));
}

#[test]
fn a_quiet_host_stops_everything() {
    let mut bench = Bench::homed();
    bench.run_silent(5_000);
    assert!(bench.events.is_empty(), "nothing's moving");
    let number = bench.ok("move 0 to=10000 sps=2000");
    bench.run_silent(1_000);
    assert_eq!(bench.state(0), State::Moving);
    bench.run_silent(1);
    assert_eq!(bench.state(0), State::Stopping);
    bench.run_silent(100);
    let at = bench.position(0);
    bench.ended(number, 0, "fault", at);
    for axis in 0..AXES {
        bench.saw(&format!("! fault axis={axis} faults=host_lost inputs=-"));
        assert!(bench.sim.board.is_enabled(axis), "it holds");
    }
    bench.refused("move 0 to=0", "faulted");
    bench.ok("clear all");
    assert!(bench.is_homed(0), "a ramp loses no steps");
    bench.ok("move 0 to=0");
    bench.sim.machine.host_closed();
    assert_eq!(bench.state(0), State::Stopping);
}

#[test]
fn a_dry_feed_is_a_fault() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=10000");
    bench.run(100);
    // The feed misses 20 ms, but the step generators don't.
    bench.sim.board.run(20 * heimdahl_sim::CYCLES_PER_MS);
    bench.run(1);
    bench.saw("! fault axis=0 faults=feed_dry inputs=-");
    assert!(!bench.is_homed(0));
}

#[test]
fn a_hot_driver_is_turned_off_and_the_rest_stop() {
    let mut bench = Bench::homed();
    bench.ok("move 1 to=10000 sps=2000");
    bench.sim.board.chip(0).status = Chip::TOO_HOT;
    bench.run(300);
    bench.saw("! fault axis=0 faults=driver inputs=-");
    assert!(!bench.sim.board.is_enabled(0) && bench.sim.board.is_enabled(1));
    assert_eq!(bench.state(1), State::Idle);
    bench.refused("clear 0", "faulted");
    bench.sim.board.chip(0).status = 0;
    bench.run(300);
    bench.ok("clear 0");
    bench.ok("enable 0");
}

#[test]
fn lost_motor_power_unhomes_everything() {
    let mut bench = Bench::homed();
    let number = bench.ok("move 0 to=10000 sps=2000");
    bench.sim.board.power(false);
    bench.run(500);
    let at = bench.position(0);
    bench.ended(number, 0, "fault", at);
    for axis in 0..AXES {
        bench.saw(&format!("! fault axis={axis} faults=power_lost inputs=-"));
        assert!(!bench.sim.board.is_enabled(axis) && !bench.is_homed(axis));
    }
    assert!(bench.events.is_empty(), "{:?}", bench.events);
    bench.refused("clear all", "faulted");
    bench.sim.board.power(true);
    bench.run(300);
    bench.ok("clear all");
    bench.ok("enable 0");
}

#[test]
fn a_power_cut_that_does_not_cut_is_latched_for_good() {
    let mut bench = Bench::configured();
    bench.ok("input probe role=limit axis=2 dir=+ cuts_power=1");
    bench.ok("enable 2");
    bench.run(300);
    bench.sim.board.hold(PROBE, true);
    bench.run(1);
    assert_eq!(bench.events, ["! cut input=probe"]);
    bench.sim.board.hold(PROBE, false);
    bench.run(198);
    assert_eq!(bench.events.len(), 1);
    bench.run(1);
    bench.saw("! fault axis=2 faults=cut_failed inputs=-");
    bench.run(100);
    bench.refused("clear all", "faulted");
    bench.refused("enable 0", "faulted");

    let mut bench = Bench::configured();
    bench.sim.board.hold(PROBE, true);
    bench.ok("input probe role=limit axis=2 dir=+ cuts_power=1");
    assert_eq!(bench.events[0], "! cut input=probe");
    bench.refused("enable 2", "faulted");
}

#[test]
fn reports_while_it_moves() {
    let mut bench = Bench::homed();
    bench.ok("report hz=50");
    bench.run(200);
    assert!(bench.events.is_empty());
    bench.ok("move 0 to=1000 sps=1000");
    bench.run(501);
    let reports = bench.events.iter().filter(|e| e.starts_with("! status "));
    assert_eq!(reports.count(), 26);
    // The position lags the steps by no more than the word being stepped.
    let moved = bench.sim.board.place(0) + 1_800;
    assert!((i64::from(bench.position(0)) - moved).abs() <= 1);
}

#[test]
fn goes_to_the_bootloader_with_every_driver_off() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=1000");
    bench.refused("bootloader", "busy");
    bench.wait();
    bench.ok("bootloader");
    assert!(bench.sim.machine.is_leaving());
    assert!((0..AXES).all(|axis| !bench.sim.board.is_enabled(axis)));
}

#[test]
fn a_gentle_move_still_stops_as_fast_as_the_axis_can() {
    for cause in ["stop", "host", "fault"] {
        let mut bench = Bench::homed();
        bench.ok("move 1 to=10000 accel=500");
        bench.run(2_500);
        match cause {
            "stop" => drop(bench.ok("stop 1")),
            "host" => bench.sim.machine.host_closed(),
            _ => {
                bench.ok("move 2 to=9000");
                bench.sim.board.hold(PROBE, true);
                bench.run(1);
            }
        }
        let place = bench.sim.board.place(1);
        bench.run(40);
        assert!(!bench.is_moving(1), "after a {cause}");
        assert!(bench.sim.board.place(1) - place < 60, "after a {cause}");
    }
}

#[test]
fn new_settings_do_not_hide_lost_power() {
    // Within one poll of each driver, and with the supply off for less than three misses.
    for off in [0, 150] {
        let mut bench = Bench::homed();
        bench.sim.board.power(false);
        for axis in 0..AXES {
            bench.ok(&format!("config {axis} current=600"));
        }
        bench.run(off);
        bench.sim.board.power(true);
        bench.run(500);
        for axis in 0..AXES {
            bench.saw(&format!("! fault axis={axis} faults=power_lost inputs=-"));
            assert!(!bench.sim.board.is_enabled(axis) && !bench.is_homed(axis));
        }
    }
}

#[test]
fn a_driver_that_will_not_take_its_settings_has_failed() {
    let mut bench = Bench::homed();
    bench.sim.board.chip(0).stuck = true;
    bench.ok("config 0 current=600");
    bench.refused("move 0 to=100", "driver");
    bench.refused("home 0", "driver");
    bench.run(500);
    bench.saw("! fault axis=0 faults=driver inputs=-");
    assert!(!bench.sim.board.is_enabled(0));
    bench.refused("clear 0", "faulted");
    bench.sim.board.chip(0).stuck = false;
    bench.run(300);
    bench.ok("clear 0");
    bench.ok("enable 0");
}

#[test]
fn after_lost_power_no_driver_is_ready_until_it_is_set_up_again() {
    let mut bench = Bench::homed();
    bench.sim.board.power(false);
    bench.sim.board.power(true);
    while bench.events.is_empty() {
        bench.run_silent(1);
    }
    for axis in 0..AXES {
        bench.saw(&format!("! fault axis={axis} faults=power_lost inputs=-"));
        bench.refused(&format!("clear {axis}"), "faulted");
    }
    bench.run(500);
    bench.ok("clear all");
    assert!(bench.events.is_empty(), "{:?}", bench.events);
}

#[test]
fn an_axis_never_configured_clears_with_the_rest() {
    let mut bench = Bench::new();
    bench.ok("config 0 current=800 microsteps=16 start=1000 top=20000 accel=100000");
    bench.run(200);
    bench.ok("enable 0");
    bench.sim.board.power(false);
    bench.run(500);
    bench.sim.board.power(true);
    bench.run(500);
    bench.ok("clear all");
    bench.refused("enable 3", "not_configured");
}

#[test]
fn a_glitch_never_sets_the_home_position() {
    // In the first seek and the second, which starts 530 ms in.
    for ms in [100, 620] {
        let mut bench = Bench::homed();
        bench.ok("move 0 to=2000");
        bench.wait();
        bench.ok("home 0");
        bench.run(ms);
        bench.sim.board.hold(X_STOP, true);
        bench.sim.board.hold(X_STOP, false);
        bench.run(1);
        assert_eq!(bench.state(0), State::Homing);
        bench.wait();
        bench.saw("! fault axis=0 faults=home_failed inputs=-");
        assert!(!bench.is_homed(0));
    }
}

#[test]
fn only_the_first_seek_is_fast() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=3000");
    bench.wait();
    bench.sim.board.steps = Some(vec![]);
    bench.ok("home 0");
    bench.wait();
    let steps = bench.sim.board.steps.take().unwrap();
    let turned = steps.iter().position(|step| step.forward).unwrap();
    let slow = steps[turned..].windows(2);
    let least = slow.map(|pair| pair[1].at - pair[0].at).min().unwrap();
    assert!(least + 2 >= u64::from(CLOCK_HZ / START), "{least} cycles");
    assert!(steps[turned..].len() > 580, "there and back again");
}

#[test]
fn a_refused_home_changes_nothing() {
    let mut bench = Bench::homed();
    bench.sim.board.hold(Z_STOP, true);
    bench.sim.board.hold(PROBE, true);
    bench.run(1);
    bench.refused("home 2", "tripped");
    assert!(bench.is_homed(2));
}

#[test]
fn a_new_home_switch_makes_the_first_homing_slow_again() {
    let mut bench = Bench::homed();
    for axis in 0..AXES {
        bench.ok(&format!("disable {axis}"));
    }
    bench.ok("input y_stop role=none");
    bench.ok("enable 0");
    assert!(homes_slowly(&mut bench));
}

#[test]
fn refuses_what_a_busy_axis_or_an_open_probe_cannot_do() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=1000");
    bench.refused("enable 0", "busy");
    bench.wait();
    bench.refused("config 0 current=0", "bad_arg");
    bench.sim.board.hold(E0_STOP, true);
    bench.run(1);
    bench.refused("probe 2 to=0 sps=500", "tripped");
    let number = bench.ok("move 2 to=0");
    bench.ended(number, 2, "done", 0);
}

#[test]
fn clear_drops_each_input_as_it_is_released() {
    // On its limit when the E-stop is pressed: it can still be backed off.
    let mut bench = Bench::homed();
    bench.ok("config 0 min=-5000");
    bench.ok("move 0 to=-3000");
    bench.wait();
    bench.sim.board.hold(TH0, true);
    bench.run(1);
    bench.sim.board.hold(TH0, false);
    bench.run(100);
    bench.refused("clear 0", "tripped");
    bench.ok("enable 0");
    bench.refused("move 0 by=-1", "faulted");
    bench.ok("move 0 by=100");
    bench.wait();
    bench.run(60);
    bench.ok("clear 0");

    // From one end's switch to the other's.
    let mut bench = Bench::homed();
    bench.ok("move 2 to=1000");
    bench.run(50);
    bench.sim.board.hold(PROBE, true);
    bench.run(30);
    bench.ok("move 2 by=-300");
    bench.run(50);
    bench.sim.board.hold(PROBE, false);
    bench.sim.board.hold(Z_STOP, true);
    bench.run(100);
    bench.refused("move 2 by=1", "faulted");
    bench.refused("clear 2", "tripped");
    bench.ok("move 2 by=100");

    // An input that was given the wrong job.
    let mut bench = Bench::configured();
    bench.sim.board.hold(TH0, true);
    bench.run(1);
    bench.refused("clear all", "tripped");
    bench.ok("input th0 role=none");
    bench.ok("clear all");
}

#[test]
fn one_driver_resetting_at_any_time_is_noticed() {
    for ms in 0..60 {
        let mut bench = Bench::homed();
        bench.ok("config 0 current=600");
        bench.run(ms);
        *bench.sim.board.chip(0) = Chip::new(0);
        bench.run(400);
        bench.saw("! fault axis=0 faults=power_lost inputs=-");
        assert!(!bench.is_homed(0), "a reset {ms} ms in");
    }
}

#[test]
fn takes_nothing_once_it_is_leaving() {
    let mut bench = Bench::configured();
    bench.ok("bootloader");
    bench.refused("enable 0", "busy");
    bench.refused("move 0 by=1", "busy");
}

#[test]
fn takes_nothing_while_it_rests() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=1000");
    bench.run(50);
    bench.ok("halt 0");
    for command in ["disable 0", "clear 0", "config 0 top=9000", "bootloader"] {
        bench.refused(command, "busy");
    }
    bench.run(REST_MS);
    bench.ok("disable 0");
}

#[test]
fn a_fault_goes_out_before_every_end_it_causes() {
    let mut bench = Bench::homed();
    bench.ok("move 0 to=1000 sps=1000");
    bench.ok("move 2 to=1000 sps=1000");
    bench.run(50);
    bench.sim.board.hold(PROBE, true);
    // The host is slow to read.
    for _ in 0..100 {
        bench.sim.run_ms();
    }
    let events: Vec<_> = std::iter::from_fn(|| bench.sim.event()).collect();
    assert_eq!(events[0], "! fault axis=2 faults=limit inputs=probe");
    assert_eq!(events.len(), 3, "{events:?}");
}

#[test]
fn checks_the_current_by_itself() {
    let mut bench = Bench::new();
    bench.refused("config 0 current=9000", "bad_arg");
    bench.ok("config 0 current=800");
    bench.ok("config 0 microsteps=16");
}

#[test]
fn the_longest_line_fits() {
    let mut worst = String::from("65535 ok state=");
    worst += &["disabled"; AXES].join(",");
    worst += &format!(" pos={}", vec![i32::MIN.to_string(); AXES].join(","));
    worst += " homed=1,1,1,1 faults=";
    let names = heimdahl_core::machine::Faults::NAMES.map(|(_, name)| name);
    worst += &vec![names.join("+"); AXES].join(",");
    worst += &format!(" warnings={}", ["hot+open_load"; AXES].join(","));
    worst += &format!(" open={}", heimdahl_sim::PROFILE.inputs.join("+"));
    assert!(worst.len() < report::MAX, "{} bytes", worst.len());
}
