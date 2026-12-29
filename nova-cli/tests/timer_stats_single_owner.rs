// SPDX-License-Identifier: MIT OR Apache-2.0

//! Registry 221.1 №2375: `_nova_timer_stats` has ONE owner (`runtime.c`).
//!
//! The counter block is a file-scope mutable variable of the header-only
//! runtime. While it was a `static` definition in `channels.h`, the multi-TU
//! build gave every module that inlines a reader or a writer of the counters
//! a private copy: a module arming a timer incremented its own copy and a
//! reader in another module kept seeing zero. The carrier puts the writer
//! and the reader in two different modules and reads every counter through
//! the reader. The single-TU control shows the same program is correct when
//! everything lands in one translation unit.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ARM: &str = "\
module timer_probe.arm

import std.time.duration

// 5 ms > 0 and no `with Time = ...`: the real-clock path,
// nova_chan_reader_close_after_ns -> Nova_Time_after, allocates a timer.
export fn arm_once() -> () {
    supervised {
        spawn {
            ro t = ChanReader.close_after(5.to_millis())
            ro _ = t.recv()
        }
    }
}
";

const READ: &str = "\
module timer_probe.read

import std.prelude.effects.{TimerMetrics}

// Independent of timer_probe.arm: in the multi-TU build this is its own
// translation unit, so these reads reach the counter through that unit's
// view of the runtime headers.
export fn total() TimerMetrics -> int => TimerMetrics.timer_alloc_total()
export fn active() TimerMetrics -> int => TimerMetrics.timer_alloc_active()
export fn fired() TimerMetrics -> int => TimerMetrics.timer_fired()
export fn cancelled() TimerMetrics -> int => TimerMetrics.timer_cancelled()
export fn longest() TimerMetrics -> int => TimerMetrics.timer_longest_pending_ms()
";

const MAIN: &str = "\
module timer_probe.main

import timer_probe.arm.{arm_once}
import timer_probe.read.{total, active, fired, cancelled, longest}

fn main() -> () {
    ro total0 = total()
    ro active0 = active()
    ro fired0 = fired()
    ro cancelled0 = cancelled()
    ro longest0 = longest()
    arm_once()
    ro total1 = total()
    ro active1 = active()
    ro fired1 = fired()
    ro cancelled1 = cancelled()
    ro longest1 = longest()
    println(\"reader total=${total1 - total0} active=${active1 - active0} fired=${fired1 - fired0} cancelled=${cancelled1 - cancelled0} longest=${longest1 - longest0}\")
}
";

fn fixture(name: &str) -> Fixture {
    let base = std::env::var_os("BB_THREAD_STORAGE")
        .map(|path| PathBuf::from(path).join("scratchpad"))
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join(format!("nova-timer-stats-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(path.join("src")).unwrap();
    fs::create_dir_all(path.join("tmp")).unwrap();
    fs::write(
        path.join("nova.toml"),
        "[package]\nname = \"timer_probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
    )
    .unwrap();
    fs::write(path.join("src/main.nv"), MAIN).unwrap();
    fs::write(path.join("src/arm.nv"), ARM).unwrap();
    fs::write(path.join("src/read.nv"), READ).unwrap();
    Fixture(path)
}

/// Build the carrier and return (stderr, the program's single stdout line).
fn build_and_run(fixture: &Path, multi_tu: bool, mode: &str) -> (String, String) {
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nova"))
        .current_dir(fixture)
        .env("NOVA_STD_PATH", rt.join("std/src"))
        .env("NOVA_CG_INCLUDE", rt.join("compiler-codegen"))
        .env("NOVA_RT_DIR", rt.join("compiler-codegen/nova_rt"))
        .env("NOVA_MULTI_TU", if multi_tu { "1" } else { "0" })
        .env("NOVA_MULTI_TU_JOBS", "2")
        .env("NOVA_MULTI_TU_LTO", "none")
        .env("NOVA_CACHE", "1")
        .env("NOVA_DAEMON", "0")
        .env("TMPDIR", fixture.join("tmp"))
        .args(["build", "src/main.nv", "--toolchain", "clang", "--mode", mode, "-o", "program"])
        .output()
        .expect("run nova build");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "{stderr}");
    let run = Command::new(fixture.join("program"))
        .current_dir(fixture)
        .output()
        .expect("run the built program");
    assert!(
        run.status.success(),
        "exit {:?}\n{}\n{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    (stderr, String::from_utf8_lossy(&run.stdout).trim().to_owned())
}

/// Deltas the reader in `timer_probe.read` observed across one armed timer:
/// (alloc_total, alloc_active, fired, cancelled, longest_pending_ms).
fn reader_deltas(stdout: &str) -> [i64; 5] {
    let fields: Vec<(&str, &str)> = stdout
        .strip_prefix("reader ")
        .expect("the reader line on stdout")
        .split(' ')
        .map(|field| field.split_once('=').expect("name=value"))
        .collect();
    let order = ["total", "active", "fired", "cancelled", "longest"];
    let mut out = [0i64; 5];
    for (slot, want) in order.iter().enumerate() {
        let (_, value) = fields
            .iter()
            .find(|(key, _)| **key == **want)
            .unwrap_or_else(|| panic!("field {want} in {stdout}"));
        out[slot] = value.parse().unwrap_or_else(|_| panic!("integer {value} in {stdout}"));
    }
    out
}

/// One armed and fired timer, seen from the reader's module.
fn assert_one_fired_timer(stdout: &str) {
    let [total, active, fired, cancelled, longest] = reader_deltas(stdout);
    assert!(total >= 1, "alloc_total not visible from the reader module: {stdout}");
    assert!(fired >= 1, "fired not visible from the reader module: {stdout}");
    assert_eq!(active, 0, "the timer is fired and released: {stdout}");
    assert_eq!(cancelled, 0, "nothing cancels the timer: {stdout}");
    assert!(longest >= 5, "longest_pending_ms not visible from the reader module: {stdout}");
}

/// Objects of the linked program that carry a definition of the counter
/// block: the single owner is `runtime.o` (inside the runtime archive).
fn definitions_in_program(program: &Path) -> usize {
    let nm = Command::new("nm").arg(program).output().expect("run nm");
    assert!(nm.status.success());
    String::from_utf8_lossy(&nm.stdout)
        .lines()
        .filter(|line| line.ends_with(" _nova_timer_stats"))
        .filter(|line| {
            let kind = line.split_whitespace().nth(1).unwrap_or("");
            kind.starts_with(['b', 'B', 'd', 'D', 'g', 'G', 's', 'S'])
        })
        .count()
}

fn module_objects(stderr: &str) -> Option<usize> {
    stderr
        .lines()
        .find_map(|line| line.strip_prefix("nova: reusing "))
        .and_then(|rest| rest.split_once(" of "))
        .map(|(_, total)| total.trim_end_matches(" module objects").parse().unwrap())
}

#[test]
fn multi_tu_reader_in_another_module_sees_timer_counters() {
    let fixture = fixture("multi-dev");
    let (stderr, stdout) = build_and_run(&fixture.0, true, "dev");
    let total = module_objects(&stderr).expect("multi-TU build shape");
    assert!(total > 2, "the modules were not split: {stderr}");
    assert_one_fired_timer(&stdout);
    assert_eq!(
        definitions_in_program(&fixture.0.join("program")),
        1,
        "the counter block is defined in more than one place"
    );
}

#[test]
fn multi_tu_release_reader_in_another_module_sees_timer_counters() {
    let fixture = fixture("multi-release");
    let (stderr, stdout) = build_and_run(&fixture.0, true, "release");
    assert!(module_objects(&stderr).is_some(), "multi-TU build shape: {stderr}");
    assert_one_fired_timer(&stdout);
    assert_eq!(
        definitions_in_program(&fixture.0.join("program")),
        1,
        "the counter block is defined in more than one place"
    );
}

#[test]
fn single_tu_control_sees_timer_counters() {
    let fixture = fixture("single-dev");
    let (stderr, stdout) = build_and_run(&fixture.0, false, "dev");
    assert!(module_objects(&stderr).is_none(), "single-TU build shape: {stderr}");
    assert_one_fired_timer(&stdout);
}
