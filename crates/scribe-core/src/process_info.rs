//! Small, OS-specific facts about another process: who it is (its executable
//! and start time, so a reused pid is never mistaken for it), how much memory
//! it holds, and a way to stop it.
//!
//! Used for the speech engine processes Scribe starts (whisper-server, the
//! Parakeet sidecar): the stale-process sweep at startup and the memory figure
//! shown next to "Keep the speech model loaded".

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What identifies one particular process. A pid alone can be reused by the
/// OS for an unrelated program, so a match needs all three fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIdentity {
    pub pid: u32,
    pub exe: PathBuf,
    /// Process start time in an OS-specific unit (a FILETIME on Windows,
    /// clock ticks since boot on Linux, microseconds since the epoch on
    /// macOS). Only ever compared with another value from this module.
    pub start_time: u64,
}

/// Reads the identity of a running process, or None when it is gone or not
/// readable by this user.
pub fn identity(pid: u32) -> Option<ProcessIdentity> {
    let (exe, start_time) = imp::exe_and_start_time(pid)?;
    Some(ProcessIdentity {
        pid,
        exe,
        start_time,
    })
}

/// True when the process `recorded` describes is still running: same pid,
/// same executable and same start time.
pub fn is_same_process_running(recorded: &ProcessIdentity) -> bool {
    identity(recorded.pid).is_some_and(|current| same_process(recorded, &current))
}

fn same_process(recorded: &ProcessIdentity, current: &ProcessIdentity) -> bool {
    recorded.pid == current.pid
        && recorded.start_time == current.start_time
        && paths_match(&recorded.exe, &current.exe)
}

fn paths_match(a: &std::path::Path, b: &std::path::Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Stops the process `recorded` describes, but only after checking it is
/// still that process. Returns true when it was running and was stopped.
///
/// The check and the stop act on one process, not twice on a pid: on
/// Windows through one handle (opened for both), on Linux through a pidfd
/// opened before the check. So if the process ends and its pid is reused in
/// between (another thread may be reaping it right now), the newcomer is
/// never stopped. macOS has no such handle and checks, then stops, by pid.
pub fn terminate_if_same(recorded: &ProcessIdentity) -> bool {
    imp::terminate_if(recorded.pid, &|current| same_process(recorded, current))
}

/// The memory a process holds, kept apart in the three senses a user can
/// compare against Task Manager. A speech engine on the graphics card holds
/// little RAM, its model in card memory, and a commit charge about as large
/// as both together; adding them up, or showing one as another, misleads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMemory {
    /// RAM only this process uses: the private working set on Windows (Task
    /// Manager's default "Memory" column), anonymous resident memory on
    /// Linux, the physical footprint Activity Monitor shows on macOS (which
    /// includes what the GPU uses there: that memory is shared).
    pub ram_bytes: Option<u64>,
    /// Dedicated graphics card memory (Task Manager's "Dedicated GPU memory"
    /// column). Measured on Windows only.
    pub gpu_bytes: Option<u64>,
    /// Windows' commit charge (Task Manager's "Commit size" column): memory
    /// Windows has promised the process, in RAM or the page file, whether or
    /// not it is used. Not RAM in use. Windows only.
    pub commit_bytes: Option<u64>,
}

impl ProcessMemory {
    /// The larger of each figure, for "the most it held while loaded".
    pub fn max(self, other: Self) -> Self {
        fn larger(a: Option<u64>, b: Option<u64>) -> Option<u64> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }
        }
        Self {
            ram_bytes: larger(self.ram_bytes, other.ram_bytes),
            gpu_bytes: larger(self.gpu_bytes, other.gpu_bytes),
            commit_bytes: larger(self.commit_bytes, other.commit_bytes),
        }
    }

    /// Whether any figure moved by at least `step` bytes from `known`.
    pub fn moved_from(&self, known: &Self, step: u64) -> bool {
        let moved = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => a.abs_diff(b) >= step,
            (a, b) => a.is_some() != b.is_some(),
        };
        moved(self.ram_bytes, known.ram_bytes)
            || moved(self.gpu_bytes, known.gpu_bytes)
            || moved(self.commit_bytes, known.commit_bytes)
    }
}

/// The process's RAM and, on Windows, its commit charge (see
/// [`ProcessMemory`]). Cheap: safe to call right after a dictation. The card
/// memory is left out; [`gpu_memory_bytes`] reads it.
pub fn memory(pid: u32) -> Option<ProcessMemory> {
    imp::memory(pid)
}

/// The process's dedicated graphics card memory, summed over the cards it
/// uses, or None when it holds none or it cannot be read (always None off
/// Windows). Reads Windows' "GPU Process Memory" performance counters, as
/// Task Manager does; that takes a few milliseconds or more, so it is read
/// in the background, never while a dictation waits.
pub fn gpu_memory_bytes(pid: u32) -> Option<u64> {
    imp::gpu_memory_bytes(pid)
}

/// Sums the "Dedicated Usage" counter instances that belong to `pid`. An
/// instance is named `pid_<pid>_luid_<adapter>_phys_<n>`, one per card the
/// process touched.
#[cfg_attr(not(windows), allow(dead_code))]
fn sum_gpu_instances<'a>(
    pid: u32,
    instances: impl IntoIterator<Item = (&'a str, i64)>,
) -> Option<u64> {
    let prefix = format!("pid_{pid}_");
    let mut total: Option<u64> = None;
    for (name, value) in instances {
        if name.starts_with(&prefix) {
            *total.get_or_insert(0) += u64::try_from(value).unwrap_or(0);
        }
    }
    total
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    use windows::{
        core::PWSTR,
        Win32::{
            Foundation::{CloseHandle, FILETIME, HANDLE},
            System::{
                Performance::{
                    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
                    PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA,
                    PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE,
                    PDH_MORE_DATA,
                },
                ProcessStatus::{
                    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
                },
                Threading::{
                    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
                    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                    PROCESS_TERMINATE,
                },
            },
        },
    };

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<OwnedHandle> {
        unsafe { OpenProcess(access, false, pid).ok().map(OwnedHandle) }
    }

    pub fn exe_and_start_time(pid: u32) -> Option<(PathBuf, u64)> {
        let handle = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        read_identity(&handle)
    }

    /// Opens the process once with both rights, checks who it is on that
    /// handle and stops that same handle: the handle keeps naming the process
    /// it was opened on, even if its pid is reused meanwhile.
    pub fn terminate_if(pid: u32, check: &dyn Fn(&super::ProcessIdentity) -> bool) -> bool {
        let Some(handle) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE) else {
            return false;
        };
        let Some((exe, start_time)) = read_identity(&handle) else {
            return false;
        };
        let current = super::ProcessIdentity {
            pid,
            exe,
            start_time,
        };
        check(&current) && unsafe { TerminateProcess(handle.0, 1).is_ok() }
    }

    fn read_identity(handle: &OwnedHandle) -> Option<(PathBuf, u64)> {
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
            .ok()?;
        }
        let exe = PathBuf::from(String::from_utf16_lossy(&buffer[..size as usize]));

        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user).ok()?;
        }
        let start = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        Some((exe, start))
    }

    /// `PROCESS_MEMORY_COUNTERS_EX2` carries the private working set (Windows
    /// 10 21H2 and later). An older Windows may refuse the larger structure or
    /// leave the field at zero; the RAM figure is then unknown rather than a
    /// guess.
    pub fn memory(pid: u32) -> Option<super::ProcessMemory> {
        let handle = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        unsafe {
            GetProcessMemoryInfo(
                handle.0,
                &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2 as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            )
            .ok()?;
        }
        let private_working_set = counters.PrivateWorkingSetSize as u64;
        Some(super::ProcessMemory {
            ram_bytes: (private_working_set > 0).then_some(private_working_set),
            gpu_bytes: None,
            commit_bytes: Some(counters.PrivateUsage as u64),
        })
    }

    struct Query(isize);

    impl Drop for Query {
        fn drop(&mut self) {
            unsafe {
                PdhCloseQuery(self.0);
            }
        }
    }

    pub fn gpu_memory_bytes(pid: u32) -> Option<u64> {
        unsafe {
            let mut raw = 0isize;
            if PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut raw) != 0 {
                return None;
            }
            let query = Query(raw);
            let mut counter = 0isize;
            // The English name works on every display language.
            if PdhAddEnglishCounterW(
                query.0,
                windows::core::w!("\\GPU Process Memory(*)\\Dedicated Usage"),
                0,
                &mut counter,
            ) != 0
            {
                return None;
            }
            if PdhCollectQueryData(query.0) != 0 {
                return None;
            }
            let mut size = 0u32;
            let mut count = 0u32;
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut size, &mut count, None)
                != PDH_MORE_DATA
            {
                return None;
            }
            // The items come first, then the instance names they point to;
            // u64 storage keeps the items aligned.
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_LARGE,
                &mut size,
                &mut count,
                Some(items),
            ) != 0
            {
                return None;
            }
            let items = std::slice::from_raw_parts(items, count as usize);
            let named: Vec<(String, i64)> = items
                .iter()
                .filter(|item| {
                    matches!(
                        item.FmtValue.CStatus,
                        PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                    )
                })
                .filter_map(|item| {
                    let name = item.szName.to_string().ok()?;
                    Some((name, item.FmtValue.Anonymous.largeValue))
                })
                .collect();
            super::sum_gpu_instances(
                pid,
                named.iter().map(|(name, value)| (name.as_str(), *value)),
            )
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::{fs, path::PathBuf, thread, time::Duration};

    pub fn exe_and_start_time(pid: u32) -> Option<(PathBuf, u64)> {
        let mut exe = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        // For an instant after `spawn` returns, a child still shows this
        // program as its own. Recorded so, it would never be recognized
        // again, and so never stopped.
        if pid != std::process::id() {
            let own = fs::read_link("/proc/self/exe").ok();
            for _ in 0..50 {
                if own.as_ref() != Some(&exe) {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
                exe = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
            }
        }
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        Some((exe, start_time_from_stat(&stat)?))
    }

    /// Field 22 of /proc/<pid>/stat (starttime). The command name in field 2
    /// may hold spaces and parentheses, so fields are counted after the last
    /// closing parenthesis.
    pub(super) fn start_time_from_stat(stat: &str) -> Option<u64> {
        let rest = &stat[stat.rfind(')')? + 1..];
        // `rest` starts at field 3 (state); starttime is field 22.
        rest.split_whitespace().nth(19)?.parse().ok()
    }

    /// Opens a pidfd first, then checks who has the pid, then signals the
    /// pidfd. The pidfd names the process that had the pid when it was
    /// opened; if the check (after it) still finds the recorded process, that
    /// is the same process, so the signal can only reach it. Kernels older
    /// than 5.3 have no pidfds: there it checks, then signals the pid.
    pub fn terminate_if(pid: u32, check: &dyn Fn(&super::ProcessIdentity) -> bool) -> bool {
        let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        let same = || super::identity(pid).is_some_and(|current| check(&current));
        if pidfd < 0 {
            return same() && unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) == 0 };
        }
        let pidfd = pidfd as libc::c_int;
        let stopped = same()
            && unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd,
                    libc::SIGKILL,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                ) == 0
            };
        unsafe {
            libc::close(pidfd);
        }
        stopped
    }

    pub fn memory(pid: u32) -> Option<super::ProcessMemory> {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let ram = status.lines().find_map(|line| {
            let value = line.strip_prefix("RssAnon:")?;
            let kib: u64 = value.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kib * 1024)
        })?;
        Some(super::ProcessMemory {
            ram_bytes: Some(ram),
            ..Default::default()
        })
    }

    pub fn gpu_memory_bytes(_pid: u32) -> Option<u64> {
        None
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::PathBuf;

    pub fn exe_and_start_time(pid: u32) -> Option<(PathBuf, u64)> {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let length = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                path.as_mut_ptr().cast(),
                path.len() as u32,
            )
        };
        if length <= 0 {
            return None;
        }
        path.truncate(length as usize);
        let exe = PathBuf::from(String::from_utf8_lossy(&path).into_owned());

        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        if read != size {
            return None;
        }
        Some((
            exe,
            info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        ))
    }

    /// macOS has no process handle to hold across the check, so this checks,
    /// then signals the pid.
    pub fn terminate_if(pid: u32, check: &dyn Fn(&super::ProcessIdentity) -> bool) -> bool {
        super::identity(pid).is_some_and(|current| check(&current))
            && unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) == 0 }
    }

    pub fn memory(pid: u32) -> Option<super::ProcessMemory> {
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::proc_pid_rusage(
                pid as libc::c_int,
                libc::RUSAGE_INFO_V2,
                (&mut info as *mut libc::rusage_info_v2).cast(),
            )
        };
        (result == 0).then_some(super::ProcessMemory {
            ram_bytes: Some(info.ri_phys_footprint),
            ..Default::default()
        })
    }

    pub fn gpu_memory_bytes(_pid: u32) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_this_process() {
        let me = identity(std::process::id()).expect("own process is readable");
        assert_eq!(me.pid, std::process::id());
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            me.exe.file_name().map(|name| name.to_ascii_lowercase()),
            exe.file_name().map(|name| name.to_ascii_lowercase())
        );
        assert!(is_same_process_running(&me));
    }

    #[test]
    fn a_reused_pid_is_not_the_same_process() {
        let me = identity(std::process::id()).unwrap();
        let other_start = ProcessIdentity {
            start_time: me.start_time + 1,
            ..me.clone()
        };
        assert!(!is_same_process_running(&other_start));
        let other_exe = ProcessIdentity {
            exe: PathBuf::from("/not/the/same/program"),
            ..me
        };
        assert!(!is_same_process_running(&other_exe));
        // Never stops a process that only shares the pid.
        assert!(!terminate_if_same(&other_exe));
    }

    /// The process is checked and stopped through one handle (a pidfd on
    /// Linux): a match stops it, a mismatch leaves it running.
    #[test]
    fn stops_only_the_recorded_process() {
        // Ten minutes, so the child cannot end by itself during the test.
        let mut command = if cfg!(windows) {
            let mut command = std::process::Command::new("ping");
            command.args(["-n", "600", "127.0.0.1"]);
            command
        } else {
            let mut command = std::process::Command::new("sleep");
            command.arg("600");
            command
        };
        let child = command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let recorded = identity(pid).expect("the child is readable");

        // A helper thread owns the `Child` and sends its exit status as soon as
        // it is gone; the 30 s deadline is on the receiving side, so a busy
        // machine cannot run a window out.
        let (tx, exit) = std::sync::mpsc::channel();
        let (kill, kill_rx) = std::sync::mpsc::channel::<()>();
        let waiter = std::thread::spawn(move || {
            let mut child = child;
            loop {
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        let _ = tx.send(Ok(status));
                        return;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error));
                        return;
                    }
                }
                // A timeout means keep waiting; a message or a dropped sender
                // means the test is over, so stop the child.
                if !matches!(
                    kill_rx.recv_timeout(std::time::Duration::from_millis(10)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    let _ = child.kill();
                    let _ = tx.send(child.wait());
                    return;
                }
            }
        });
        // Stops and reaps the child on every exit path, a failed assertion
        // included, so a failure cannot leave a ten minute process behind. The
        // helper kills through its own `Child` handle (never a raw pid, which
        // could be reused after a reap), or has already returned.
        struct Guard {
            kill: Option<std::sync::mpsc::Sender<()>>,
            waiter: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                drop(self.kill.take());
                if let Some(waiter) = self.waiter.take() {
                    let _ = waiter.join();
                }
            }
        }
        let _guard = Guard {
            kill: Some(kill),
            waiter: Some(waiter),
        };

        let started_later = ProcessIdentity {
            start_time: recorded.start_time + 1,
            ..recorded.clone()
        };
        assert!(!terminate_if_same(&started_later));
        assert!(
            matches!(exit.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)),
            "a mismatch stopped it"
        );

        assert!(terminate_if_same(&recorded));
        let status = exit
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the child was not stopped within 30 s")
            .unwrap();
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGKILL),
            "the child did not die from SIGKILL: {status:?}"
        );
        #[cfg(windows)]
        assert!(!status.success(), "the child exited by itself");
        // Gone (and reaped): nothing to stop any more.
        assert!(!terminate_if_same(&recorded));
    }

    #[test]
    fn reads_own_memory() {
        let own = memory(std::process::id()).expect("own memory is readable");
        assert!(own.ram_bytes.is_some_and(|bytes| bytes > 0), "{own:?}");
        // Commit is a Windows figure, and never below the private RAM.
        if cfg!(windows) {
            assert!(own.commit_bytes >= own.ram_bytes, "{own:?}");
        } else {
            assert_eq!(own.commit_bytes, None);
        }
        assert_eq!(own.gpu_bytes, None, "card memory is read separately");
    }

    #[test]
    fn a_process_without_card_memory_reads_none() {
        // This test process never touches a graphics card.
        assert_eq!(gpu_memory_bytes(std::process::id()), None);
    }

    #[test]
    fn card_memory_sums_only_this_processes_instances() {
        let instances = [
            ("pid_42_luid_0x00000000_0x0000D1A5_phys_0", 800),
            ("pid_42_luid_0x00000000_0x0000E2B6_phys_0", 7),
            ("pid_420_luid_0x00000000_0x0000D1A5_phys_0", 5_000),
            ("pid_4_luid_0x00000000_0x0000D1A5_phys_0", 9_000),
        ];
        assert_eq!(sum_gpu_instances(42, instances), Some(807));
        assert_eq!(sum_gpu_instances(43, instances), None);
        assert_eq!(sum_gpu_instances(7, [("pid_7_luid_x_phys_0", -1)]), Some(0));
    }

    #[test]
    fn memory_peaks_and_moves_per_figure() {
        let mb = 1024 * 1024;
        let loaded = ProcessMemory {
            ram_bytes: Some(80 * mb),
            gpu_bytes: None,
            commit_bytes: Some(1_200 * mb),
        };
        let later = ProcessMemory {
            ram_bytes: Some(70 * mb),
            gpu_bytes: Some(800 * mb),
            commit_bytes: Some(1_250 * mb),
        };
        assert_eq!(
            loaded.max(later),
            ProcessMemory {
                ram_bytes: Some(80 * mb),
                gpu_bytes: Some(800 * mb),
                commit_bytes: Some(1_250 * mb),
            }
        );
        assert!(!loaded.moved_from(&loaded, 4 * mb));
        assert!(later.moved_from(&loaded, 4 * mb), "card memory appeared");
        let nudged = ProcessMemory {
            ram_bytes: Some(81 * mb),
            ..loaded
        };
        assert!(!nudged.moved_from(&loaded, 4 * mb));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_start_time_after_a_tricky_command_name() {
        let stat =
            "1234 (a) b (c) S 1 1234 1234 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        assert_eq!(imp::start_time_from_stat(stat), Some(987654));
    }
}
