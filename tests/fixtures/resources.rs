// Process-local counters for isolated, single-threaded headless soak runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resources {
    pub descriptors: usize,
    pub threads: i32,
}

pub fn resources() -> Resources {
    use std::mem::{size_of, zeroed};
    // SAFETY: these C structs are plain integer fields; buffers and sizes match
    // the requested libproc flavors, and only our own process is inspected.
    unsafe {
        let mut task: libc::proc_taskinfo = zeroed();
        let count = libc::proc_pidinfo(
            std::process::id() as i32,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut task as *mut libc::proc_taskinfo).cast(),
            size_of::<libc::proc_taskinfo>() as i32,
        );
        assert_eq!(count as usize, size_of::<libc::proc_taskinfo>());
        let mut fds: [libc::proc_fdinfo; 1024] = zeroed();
        let count = libc::proc_pidinfo(
            std::process::id() as i32,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            size_of_val(&fds) as i32,
        );
        assert!(count > 0 && (count as usize) < size_of_val(&fds));
        Resources {
            descriptors: count as usize / size_of::<libc::proc_fdinfo>(),
            threads: task.pti_threadnum,
        }
    }
}

fn thread_ids() -> Vec<u64> {
    let mut ids = [0_u64; 1024];
    // SAFETY: fixed, correctly sized output buffer for our own process.
    let count = unsafe {
        libc::proc_pidinfo(
            std::process::id() as i32,
            6,
            0, // SDK PROC_PIDLISTTHREADS
            ids.as_mut_ptr().cast(),
            std::mem::size_of_val(&ids) as i32,
        )
    };
    assert!(count > 0 && (count as usize) < std::mem::size_of_val(&ids));
    ids[..count as usize / std::mem::size_of::<u64>()].to_vec()
}

fn thread_details() -> Vec<String> {
    thread_ids()
        .into_iter()
        .map(|id| {
            // SAFETY: zeroed integer/C-char struct and a matching output size.
            let mut info: libc::proc_threadinfo = unsafe { std::mem::zeroed() };
            let count = unsafe {
                libc::proc_pidinfo(
                    std::process::id() as i32,
                    libc::PROC_PIDTHREADINFO,
                    id,
                    (&mut info as *mut libc::proc_threadinfo).cast(),
                    std::mem::size_of_val(&info) as i32,
                )
            };
            if count as usize != std::mem::size_of_val(&info) {
                return format!("{id:#x}:exited-during-query");
            }
            let name: Vec<u8> = info
                .pth_name
                .iter()
                .take_while(|&&byte| byte != 0)
                .map(|&byte| byte as u8)
                .collect();
            format!(
                "{id:#x}:{}:state={}",
                String::from_utf8_lossy(&name),
                info.pth_run_state
            )
        })
        .collect()
}

#[derive(Debug)]
pub struct Plateau {
    pub first: Resources,
    pub last: Resources,
    pub peak: Resources,
    pub samples: usize,
    pub elapsed: std::time::Duration,
}

/// Observe the original exact baseline for three consecutive samples. Explicit
/// pthread joins on macOS may precede final kernel thread teardown; neither a
/// single high sample nor a single low sample establishes a resource plateau.
/// The timeout is an observation/acceptance budget, not a hard runtime bound:
/// synchronous native calls, diagnostics and OS scheduling cannot be preempted.
pub fn observe_plateau(
    expected: Resources,
    mut sample: impl FnMut() -> Resources,
    mut elapsed: impl FnMut() -> std::time::Duration,
    mut wait: impl FnMut(std::time::Duration),
    timeout: std::time::Duration,
) -> Result<Plateau, Plateau> {
    use std::time::Duration;
    let start = elapsed();
    let first = sample();
    let mut report = Plateau {
        first,
        last: first,
        peak: first,
        samples: 1,
        elapsed: elapsed() - start,
    };
    let mut consecutive = 0;
    loop {
        // Include sampler latency, and never accept a late "good" observation.
        report.elapsed = elapsed() - start;
        if report.elapsed >= timeout {
            return Err(report);
        }
        if report.last == expected {
            consecutive += 1;
        } else {
            consecutive = 0;
        }
        if consecutive == 3 {
            return Ok(report);
        }
        wait(Duration::from_millis(1).min(timeout - report.elapsed));
        // Oversleep must not knowingly start another synchronous native query.
        report.elapsed = elapsed() - start;
        if report.elapsed >= timeout {
            return Err(report);
        }
        report.last = sample();
        report.samples += 1;
        report.peak.descriptors = report.peak.descriptors.max(report.last.descriptors);
        report.peak.threads = report.peak.threads.max(report.last.threads);
    }
}

pub fn assert_plateau(expected: Resources) -> Resources {
    let start = std::time::Instant::now();
    let result = observe_plateau(
        expected,
        resources,
        || start.elapsed(),
        std::thread::sleep,
        std::time::Duration::from_millis(250),
    );
    let report = match result {
        Ok(report) => report,
        Err(report) => panic!("{}", plateau_failure(expected, &report, thread_details)),
    };
    println!("resource_plateau expected={expected:?} first={:?} last={:?} peak={:?} samples={} elapsed={:?}",
        report.first, report.last, report.peak, report.samples, report.elapsed);
    report.last
}

pub fn plateau_failure(
    expected: Resources,
    report: &Plateau,
    details: impl FnOnce() -> Vec<String>,
) -> String {
    let primary = format!(
        "resource baseline did not stabilize within the 250ms observation budget: \
         expected={expected:?} observation={report:?}"
    );
    // Secondary enumeration is best effort; unlike the primary resource sample,
    // its panic must not discard the plateau evidence already collected.
    let details = std::panic::catch_unwind(std::panic::AssertUnwindSafe(details))
        .map(|threads| format!("{threads:?}"))
        .unwrap_or_else(|_| "thread diagnostics unavailable (panicked)".into());
    format!("{primary} remaining_threads={details}")
}
