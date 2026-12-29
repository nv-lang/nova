//! Compiler-free child-process capture and timeout utilities.
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// A timed-out child is killed with its descendants: a test binary may leave
/// a grandchild that holds pipes or keeps running after the direct child is
/// gone. On Unix the child gets its own process group; on Windows `taskkill
/// /T` walks the tree.
#[cfg(unix)]
fn configure_process_group(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(not(unix))]
fn configure_process_group(_cmd: &mut Command) {}

#[cfg(windows)]
fn kill_process_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let pid = child.id().to_string();
    let _ = Command::new("taskkill")
        .args(["/PID", &pid, "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

#[cfg(unix)]
fn kill_process_tree(child: &mut Child) {
    let pid = child.id() as libc::pid_t;
    // Never signal our own group if the caller supplied a child spawned
    // outside run_with_timeout.
    let group = unsafe { libc::getpgid(pid) };
    if group == pid {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    } else {
        let _ = child.kill();
    }
}

#[cfg(not(any(unix, windows)))]
fn kill_process_tree(child: &mut Child) {
    let _ = child.kill();
}

fn reap_with_timeout(child: &mut Child, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

// Plan 26 F.16 #8: poll quickly for short-lived children and cap the
// backoff at 50 ms for long waits.
const POLL_STEPS_MS: [u64; 6] = [1, 2, 5, 10, 25, 50];

fn poll_delay(step: usize, remaining: Duration) -> Duration {
    Duration::from_millis(POLL_STEPS_MS[step]).min(remaining)
}

pub fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
) -> std::io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    let mut step = 0usize;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            // Registry 221.1 No.2133: where the process stands, read before the
            // kill -- after it there is nothing left to ask. Diagnostics only,
            // and only when asked for (the runner's NOVA_DEBUG_TIMEOUT_DUMP).
            timeout_thread_snapshot(child);
            kill_process_tree(child);
            let _ = child.kill();
            // Do not block forever if the kill itself did not land.
            reap_with_timeout(child, Duration::from_secs(5));
            return Ok(None);
        }
        std::thread::sleep(poll_delay(step, remaining));
        step = (step + 1).min(POLL_STEPS_MS.len() - 1);
    }
}

/// Registry 221.1 No.2133: where every thread of a process that ran past its
/// limit stands, printed to the runner's stderr before the kill -- after it
/// there is nothing left to ask. Diagnostics only, and only when asked for
/// (the runner's NOVA_DEBUG_TIMEOUT_DUMP). Read from /proc, which needs no
/// ptrace: `gdb -p` from a sibling is refused by Yama's ptrace_scope=1 on the
/// runners, and the process is about to be killed anyway. Per thread: the
/// scheduler state, the kernel wait channel, and the syscall it is blocked
/// in when /proc gives it (its number and arguments as the kernel reports
/// them; `running` when it is not blocked, `unavailable` when ptrace_scope
/// refuses the read). Linux only; a silent no-op elsewhere.
#[cfg(target_os = "linux")]
pub fn timeout_thread_snapshot(child: &Child) {
    use std::io::Write;
    if std::env::var("NOVA_DEBUG_TIMEOUT_DUMP").as_deref() != Ok("1") {
        return;
    }
    let _ = std::io::stderr().write_all(thread_snapshot_text(child.id()).as_bytes());
}

/// The text `timeout_thread_snapshot` prints for the process `pid`, between
/// the two markers the gate prints by name.
#[cfg(target_os = "linux")]
pub fn thread_snapshot_text(pid: u32) -> String {
    use std::io::Read;
    let mut out = format!("=== TIMEOUT THREADS === pid {pid}\n");
    let task_dir = format!("/proc/{pid}/task");
    let Ok(entries) = std::fs::read_dir(&task_dir) else {
        out.push_str(&format!(
            "  (no {task_dir}: the process is gone or /proc is not mounted)\n=== END THREADS ===\n"
        ));
        return out;
    };
    let mut tids: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok()))
        .collect();
    tids.sort_unstable();
    for tid in tids {
        let read = |what: &str| -> String {
            let mut buf = String::new();
            std::fs::File::open(format!("/proc/{pid}/task/{tid}/{what}"))
                .and_then(|mut f| f.read_to_string(&mut buf))
                .ok();
            buf.trim().to_string()
        };
        let state = read("stat").split_whitespace().nth(2).unwrap_or("?").to_string();
        let wchan = read("wchan");
        let syscall = read("syscall");
        let syscall = if syscall.is_empty() { "unavailable".to_string() } else { syscall };
        out.push_str(&format!(
            "  thread {tid}: state={state} wchan={wchan} syscall={syscall}\n"
        ));
    }
    out.push_str("=== END THREADS ===\n");
    out
}

#[cfg(not(target_os = "linux"))]
pub fn timeout_thread_snapshot(_child: &Child) {}

/// Plan 26 Ф.16 #2: join thread с safety-timeout. Возвращает результат
/// если поток закончил в течение `timeout`, иначе detach + empty default.
/// Cross-platform через mpsc channel — std::thread::JoinHandle не
/// предоставляет timed join.
fn join_with_timeout(handle: std::thread::JoinHandle<Vec<u8>>, timeout: Duration) -> Vec<u8> {
    use std::sync::mpsc;
    // Re-wrap join'а в отдельном thread'е → result через channel.
    // Если channel.recv_timeout вернул Err — оригинальный поток detach'нут
    // (он живёт до конца process'а, но мы не блокированы).
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = handle.join().unwrap_or_default();
        let _ = tx.send(result);
    });
    rx.recv_timeout(timeout).unwrap_or_default()
}

/// Plan 209 Ф.2: synthesize a plain success/failure `ExitStatus`. The
/// multi-TU compile+link path (`compile_multi_tu_to_exe`) runs SEVERAL
/// subprocesses (N parallel part compiles + a link) folded into one
/// `anyhow::Result` — this lets `run_one` feed that single verdict into the
/// SAME `(CapturedOutput, ExitStatus)`-shaped post-cc branching
/// (`EXPECT_CC_ERROR` matching, run-the-exe, …) that a real single child
/// process's exit status already drives for the single-TU path, without
/// duplicating that (large) downstream logic.
#[cfg(target_os = "windows")]
pub fn synth_exit_status(success: bool) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    ExitStatus::from_raw(if success { 0 } else { 1 })
}
#[cfg(not(target_os = "windows"))]
pub fn synth_exit_status(success: bool) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(if success { 0 } else { 1 })
}

/// Имя сигнала, которым убит процесс, — или пустая строка, если он завершился
/// сам (реестр 221.1 №975).
///
/// ЗАЧЕМ. `ExitStatus::code()` на Unix возвращает `None` РОВНО тогда, когда
/// процесс завершён сигналом, а вызывающий сводит это к `-1`. В отчёте все
/// сигналы становятся неотличимы: OOM-killer (`SIGKILL`), переполнение стека
/// (`SIGSEGV`) и паника рантайма (`SIGABRT`) печатаются ОДНИМ И ТЕМ ЖЕ
/// `exit=-1 (0xFFFFFFFF)`. Соседний комментарий ниже верно говорит, что код
/// возврата диагностичен, и перечисляет NT-статусы — но это ВИНДОВЫЕ коды, а
/// юниксовый эквивалент терялся. Из-за этого причина падения
/// `presume_446_stress` на CI (реестр №968, №862, №855) не устанавливалась
/// месяцами: три подозреваемых ведут к разной работе, а различает их ровно
/// номер сигнала.
///
/// На Windows `code()` всегда `Some`, поэтому там возвращается пустая строка и
/// вид сообщения не меняется.
#[cfg(target_os = "windows")]
pub fn signal_note(_status: &ExitStatus) -> String {
    String::new()
}
#[cfg(not(target_os = "windows"))]
pub fn signal_note(status: &ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match status.signal() {
        None => String::new(),
        Some(n) => {
            // Только те, что реально встречаются у нас; остальные — числом.
            let name = match n {
                2 => "SIGINT",
                4 => "SIGILL",
                6 => "SIGABRT",
                8 => "SIGFPE",
                9 => "SIGKILL",
                11 => "SIGSEGV",
                13 => "SIGPIPE",
                15 => "SIGTERM",
                24 => "SIGXCPU",
                _ => "",
            };
            if name.is_empty() {
                format!(", убит сигналом {}", n)
            } else {
                format!(", убит сигналом {}({})", name, n)
            }
        }
    }
}

/// Капчуренный output после run с timeout. Заменяет `Output` из
/// `Command::output()` — там нет варианта «убит по таймауту».
pub struct CapturedOutput {
    pub status: Option<ExitStatus>, // None = timeout
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub elapsed: Duration,
}

pub fn run_with_timeout(mut cmd: Command, timeout: Duration) -> std::io::Result<CapturedOutput> {
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    configure_process_group(&mut cmd);
    let start = Instant::now();
    let mut child = cmd.spawn()?;

    // Drain stdout/stderr в фоновых потоках, чтобы не deadlock'нуть
    // на полном pipe-buffer'е (Windows ~4 KB, Linux ~64 KB).
    // Plan 26 Ф.15: explicit error если pipe internal-invariant нарушен
    // вместо panic. `Stdio::piped()` гарантирует Some(...), но defensive.
    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "child stdout pipe missing",
            ))
        }
    };
    let stderr = match child.stderr.take() {
        Some(s) => s,
        None => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "child stderr pipe missing",
            ))
        }
    };
    // Plan 26 Ф.15: read buffer cap. Тест, печатающий 100 MB stdout
    // (бесконечный print-loop), не должен OOM'нуть runner. Cap = 4 MB —
    // больше чем хватит для real test output, меньше чем разумный stress.
    // Plan 26 Ф.16 #9: при переполнении добавляем truncation marker —
    // silent truncate скрывал бы важные ошибки в конце stdout.
    const READ_CAP: u64 = 4 * 1024 * 1024;
    const TRUNC_MARKER: &[u8] = b"\n... (output truncated at 4 MB)\n";
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut s = std::io::Read::take(stdout, READ_CAP);
        let _ = std::io::Read::read_to_end(&mut s, &mut buf);
        if buf.len() as u64 == READ_CAP {
            buf.extend_from_slice(TRUNC_MARKER);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut s = std::io::Read::take(stderr, READ_CAP);
        let _ = std::io::Read::read_to_end(&mut s, &mut buf);
        if buf.len() as u64 == READ_CAP {
            buf.extend_from_slice(TRUNC_MARKER);
        }
        buf
    });

    let status = wait_with_timeout(&mut child, timeout)?;
    // Plan 26 Ф.16 #2: thread join с safety-timeout. После kill child'а
    // pipe должен закрыться → read_to_end вернётся. На Windows
    // TerminateProcess не всегда закрывает pipe handles немедленно;
    // если drain thread висит — лучше потерять часть output'а чем
    // hang'нуть runner. 500ms — generous для real-world Windows close.
    let stdout_bytes = join_with_timeout(stdout_handle, Duration::from_millis(500));
    let stderr_bytes = join_with_timeout(stderr_handle, Duration::from_millis(500));
    Ok(CapturedOutput {
        status,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        elapsed: start.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_backoff_stops_at_deadline() {
        let mut remaining = Duration::from_millis(50);
        for (step, expected_ms) in [1, 2, 5, 10, 25, 7].into_iter().enumerate() {
            let delay = poll_delay(step, remaining);
            assert_eq!(delay, Duration::from_millis(expected_ms));
            remaining -= delay;
        }
        assert!(remaining.is_zero());

        // Preserve the fraction instead of turning a positive remainder
        // into a zero-length sleep.
        let fraction = Duration::from_micros(500);
        assert_eq!(poll_delay(5, fraction), fraction);
        assert_eq!(
            poll_delay(5, Duration::from_secs(1)),
            Duration::from_millis(50)
        );
    }

    #[test]
    fn observed_child_exit_takes_precedence_over_expired_deadline() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let status = child.wait().unwrap();
        assert!(status.success());
        assert_eq!(
            wait_with_timeout(&mut child, Duration::ZERO).unwrap(),
            Some(status)
        );
    }

    /// No.2133: the snapshot reads real /proc entries of a live process and
    /// closes both markers.
    #[cfg(target_os = "linux")]
    #[test]
    fn timeout_thread_snapshot_reads_every_thread() {
        let mut child = Command::new("sleep").arg("30").stdout(Stdio::null()).spawn().unwrap();
        let out = thread_snapshot_text(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(out.starts_with("=== TIMEOUT THREADS ==="), "{out}");
        assert!(out.ends_with("=== END THREADS ===\n"), "{out}");
        assert!(out.contains(&format!("thread {}: state=", child.id())), "{out}");
        assert!(out.contains("wchan="), "{out}");
    }

    /// No.2133: a pid that does not exist names the missing directory and
    /// still closes the block.
    #[cfg(target_os = "linux")]
    #[test]
    fn timeout_thread_snapshot_of_a_gone_process_closes_the_block() {
        let out = thread_snapshot_text(u32::MAX - 1);
        assert!(out.contains("no /proc/") && out.ends_with("=== END THREADS ===\n"), "{out}");
    }

    use std::path::PathBuf;

    #[test]
    fn marker_writer() {
        if let Some(marker) = std::env::var_os("NOVA_TREE_KILL_MARKER") {
            std::thread::sleep(Duration::from_secs(2));
            let _ = std::fs::write(PathBuf::from(marker), b"alive");
        }
    }

    #[test]
    fn tree_kill_helper() {
        if std::env::var_os("NOVA_TREE_KILL_HELPER").is_none() {
            return;
        }
        let marker =
            std::env::var("NOVA_TREE_KILL_MARKER").expect("marker path is set by the parent");

        let mut grandchild =
            Command::new(std::env::current_exe().expect("the test binary is known"));
        grandchild
            .arg("--exact")
            .arg("process::tests::marker_writer")
            .arg("--nocapture");
        grandchild.env("NOVA_TREE_KILL_MARKER", &marker);
        grandchild
            .spawn()
            .expect("the helper must be able to start the marker writer");
        std::thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn timeout_kills_process_tree() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock before the epoch")
            .as_nanos();
        let marker = std::env::temp_dir().join(format!(
            "nova-tree-kill-{}-{}.txt",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_file(&marker);

        let mut cmd = Command::new(std::env::current_exe().expect("the test binary is known"));
        cmd.arg("--exact")
            .arg("process::tests::tree_kill_helper")
            .arg("--nocapture");
        cmd.env("NOVA_TREE_KILL_HELPER", "1");
        cmd.env("NOVA_TREE_KILL_MARKER", &marker);

        let out = run_with_timeout(cmd, Duration::from_millis(500))
            .expect("the helper test binary must start");
        assert!(
            out.status.is_none(),
            "the helper must be killed by the timeout"
        );

        std::thread::sleep(Duration::from_secs(3));
        let survived = marker.exists();
        let _ = std::fs::remove_file(&marker);
        assert!(!survived, "a grandchild survived the timeout");
    }
}
