// SPDX-License-Identifier: MIT OR Apache-2.0
use super::capture_vcvars_env;
use crate::process::run_with_timeout;
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[test]
fn vcvars_capture_child_probe() {
    let Some(batch) = std::env::var_os("NOVA_VCVARS_TEST_BATCH") else {
        return;
    };
    let expected = std::env::var_os("NOVA_VCVARS_TEST_EXPECTED").unwrap();
    let vars = capture_vcvars_env(&PathBuf::from(batch)).unwrap();
    for key in ["TMP", "TEMP", "TMPDIR"] {
        let actual = vars
            .iter()
            .rev()
            .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(key));
        assert_eq!(
            actual.map(|(_, v)| v),
            Some(&expected),
            "controlled {key} round trip"
        );
    }
    println!("vcvars probe checked three controlled paths");
}

fn round_trip(no_window: bool) {
    let tag = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vcvars-\u{0415}\u{0432}\u{0433}\u{0435}\u{043d}\u{0438}\u{0439}-{}-{tag}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let batch = dir.join("vcvars64.bat");
    std::fs::write(&batch, b"@echo off\r\nexit /b 0\r\n").unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "windows_vcvars_tests::vcvars_capture_child_probe",
        "--nocapture",
    ]);
    child
        .env("NOVA_VCVARS_TEST_BATCH", &batch)
        .env("NOVA_VCVARS_TEST_EXPECTED", &dir);
    for key in ["TMP", "TEMP", "TMPDIR"] {
        child.env(key, &dir);
    }
    child.creation_flags(if no_window { 0x0800_0000 } else { 0 });
    let result = run_with_timeout(child, Duration::from_secs(30));
    let _ = std::fs::remove_file(&batch);
    let _ = std::fs::remove_dir(&dir);
    let output = result.unwrap();
    assert!(
        output.status.is_some_and(|s| s.success()),
        "controlled child failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout)
        .contains("vcvars probe checked three controlled paths"));
}

#[test]
fn vcvars_env_round_trips_default_launch() {
    round_trip(false);
}

#[test]
fn vcvars_env_round_trips_without_console() {
    round_trip(true);
}
#[test]
fn vcvars_utf16_parser_preserves_values_and_drive_entries() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let text = "TMP=C:\\Users\\\u{0415}\u{0432}\u{0433}\u{0435}\u{043d}\u{0438}\u{0439}\r\nEMPTY=\r\nEQ= x=y \r\n=C:=C:\\there\r\n";
    let mut words: Vec<u16> = text.encode_utf16().collect();
    words.extend("ODD=".encode_utf16());
    words.extend([0xd800, 13, 10]);
    for bom in [false, true] {
        let mut bytes = if bom { vec![0xff, 0xfe] } else { Vec::new() };
        bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
        let vars = super::decode_vcvars_env(&bytes).unwrap();
        assert_eq!(vars.len(), 5);
        assert_eq!(
            vars[0].1,
            OsString::from("C:\\Users\\\u{0415}\u{0432}\u{0433}\u{0435}\u{043d}\u{0438}\u{0439}")
        );
        assert_eq!(vars[1].1, OsString::new());
        assert_eq!(vars[2].1, OsString::from(" x=y "));
        assert_eq!(
            vars[3],
            (OsString::from("=C:"), OsString::from("C:\\there"))
        );
        assert_eq!(vars[4].1.encode_wide().collect::<Vec<_>>(), vec![0xd800]);
        assert_eq!(vars[4].1, OsString::from_wide(&[0xd800]));
    }
}

#[test]
fn vcvars_utf16_parser_rejects_truncated_code_units() {
    assert!(super::decode_vcvars_env(&[b'T']).is_err());
}
