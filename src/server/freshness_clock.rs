//! feature-aca-ha ITEM-020 (OD-005, C-06/C-07): the local elapsed-time
//! source of three freshness bounds: a reader's confirmation age, a tenant
//! projection's causal budget and the full-feed control-state cache age.
//!
//! On Linux it is the kernel's `CLOCK_BOOTTIME`, which, unlike
//! `CLOCK_MONOTONIC` (behind `Instant`), keeps counting while the system
//! is suspended, so a suspend the kernel accounts for consumes those
//! bounds as running time does. Each reading is converted checked; a read
//! that fails or is out of range is `None`, never another clock's value or
//! a sentinel, and every caller fails closed on it. Elsewhere it is
//! `Instant`, as before, which may exclude system sleep. Neither covers a
//! VM pause or migration the guest kernel does not account for.

#[cfg(not(target_os = "linux"))]
use std::sync::OnceLock;
use std::time::Duration;
#[cfg(not(target_os = "linux"))]
use std::time::Instant;

/// Time since an arbitrary fixed origin (boot, on Linux); `None` when the
/// clock cannot be read.
pub(super) fn now() -> Option<Duration> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `clock_gettime` only writes the `timespec` it is given,
        // which `boottime` owns for the duration of the call.
        boottime(|id, time| unsafe { libc::clock_gettime(id, time) })
    }
    #[cfg(not(target_os = "linux"))]
    {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        let origin = *ORIGIN.get_or_init(Instant::now);
        Instant::now().checked_duration_since(origin)
    }
}

/// [`now`] in whole milliseconds, rounded down.
pub(super) fn now_ms() -> Option<u64> {
    millis(now()?)
}

fn millis(time: Duration) -> Option<u64> {
    u64::try_from(time.as_millis()).ok()
}

/// Reads `CLOCK_BOOTTIME` through `gettime` (`clock_gettime`).
#[cfg(target_os = "linux")]
fn boottime(
    gettime: impl FnOnce(libc::clockid_t, &mut libc::timespec) -> libc::c_int,
) -> Option<Duration> {
    // SAFETY: all-zero bytes are a valid `timespec`.
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    if gettime(libc::CLOCK_BOOTTIME, &mut time) != 0 {
        return None;
    }
    let seconds = u64::try_from(time.tv_sec).ok()?;
    let nanos = u32::try_from(time.tv_nsec)
        .ok()
        .filter(|nanos| *nanos < 1_000_000_000)?;
    Some(Duration::new(seconds, nanos))
}

/// Test-only: the kernel's `CLOCK_BOOTTIME`, read directly.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn kernel_boottime() -> Duration {
    // SAFETY: all-zero bytes are a valid `timespec`.
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: `time` is a valid, writable `timespec`.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
    assert_eq!(read, 0, "CLOCK_BOOTTIME is readable");
    Duration::new(
        u64::try_from(time.tv_sec).unwrap(),
        u32::try_from(time.tv_nsec).unwrap(),
    )
}

/// Test-only: [`kernel_boottime`] in whole milliseconds, rounded down.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn kernel_boottime_ms() -> u64 {
    u64::try_from(kernel_boottime().as_millis()).unwrap()
}

/// Test-only: this thread's fake kernel, read through the same checked
/// conversion as the real one. Its `CLOCK_MONOTONIC` stops while the
/// system is suspended; its `CLOCK_BOOTTIME` keeps counting.
#[cfg(all(test, target_os = "linux"))]
pub(super) mod fake {
    use std::cell::Cell;
    use std::time::Duration;

    thread_local! {
        /// (running, suspended) time since boot; `None` fails every read.
        static KERNEL: Cell<Option<(Duration, Duration)>> = const { Cell::new(None) };
    }

    /// Boots this thread's kernel 100 s ago, never suspended.
    pub(in crate::server) fn boot() {
        KERNEL.set(Some((Duration::from_secs(100), Duration::ZERO)));
    }

    /// Runs for `ms`: both clocks advance.
    pub(in crate::server) fn run(ms: u64) {
        let (running, suspended) = KERNEL.get().unwrap();
        KERNEL.set(Some((running + Duration::from_millis(ms), suspended)));
    }

    /// Suspends for `ms`, reported by the kernel: only `CLOCK_BOOTTIME`
    /// advances.
    pub(in crate::server) fn suspend(ms: u64) {
        let (running, suspended) = KERNEL.get().unwrap();
        KERNEL.set(Some((running, suspended + Duration::from_millis(ms))));
    }

    /// Fails every read until the next `boot`.
    pub(in crate::server) fn break_clock() {
        KERNEL.set(None);
    }

    /// `clock_gettime` on this thread's kernel.
    pub(super) fn clock_gettime(id: libc::clockid_t, time: &mut libc::timespec) -> libc::c_int {
        let Some((running, suspended)) = KERNEL.get() else {
            return -1;
        };
        let at = match id {
            libc::CLOCK_MONOTONIC => running,
            libc::CLOCK_BOOTTIME => running + suspended,
            _ => return -1,
        };
        time.tv_sec = libc::time_t::try_from(at.as_secs()).unwrap();
        time.tv_nsec = i32::try_from(at.subsec_nanos()).unwrap().into();
        0
    }

    /// The freshness clock on this thread's kernel.
    pub(in crate::server) fn now() -> Option<Duration> {
        super::boottime(clock_gettime)
    }

    /// [`now`] in whole milliseconds, as [`super::now_ms`].
    pub(in crate::server) fn now_ms() -> Option<u64> {
        super::millis(now()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_do_not_go_backwards() {
        let first = now().unwrap();
        assert!(now().unwrap() >= first);
        assert!(now_ms().unwrap() >= millis(first).unwrap());
        assert_eq!(millis(Duration::from_nanos(1_999_999)), Some(1));
        assert_eq!(millis(Duration::MAX), None);
    }

    /// A suspend the kernel reports counts, though `CLOCK_MONOTONIC`
    /// stopped during it: a confirmation 1 ms inside a 30 s bound before a
    /// 30 s suspend is past the bound after it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reported_suspend_counts() {
        let monotonic = || {
            let mut time = zeroed();
            assert_eq!(fake::clock_gettime(libc::CLOCK_MONOTONIC, &mut time), 0);
            (time.tv_sec, time.tv_nsec)
        };
        fake::boot();
        let anchor = fake::now_ms().unwrap();
        fake::run(1);
        let before = monotonic();
        fake::suspend(30_000);
        assert_eq!(monotonic(), before, "the monotonic clock stopped");
        assert_eq!(fake::now_ms().unwrap() - anchor, 30_001);
    }

    /// No fallback: a failed read, and seconds or nanoseconds outside a
    /// `Duration`'s range, read as unavailable rather than as some value.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_or_out_of_range_boottime_is_unavailable() {
        fake::boot();
        fake::break_clock();
        assert_eq!(fake::now(), None);
        assert_eq!(fake::now_ms(), None);
        let read = |sec: libc::time_t, nsec: i32, result: libc::c_int| {
            boottime(|id, time| {
                assert_eq!(id, libc::CLOCK_BOOTTIME);
                time.tv_sec = sec;
                time.tv_nsec = nsec.into();
                result
            })
        };
        assert_eq!(read(5, 0, -1), None);
        assert_eq!(read(-1, 0, 0), None);
        assert_eq!(read(5, -1, 0), None);
        assert_eq!(read(5, 1_000_000_000, 0), None);
        assert_eq!(read(5, 999_999_999, 0), Some(Duration::new(5, 999_999_999)));
        assert_eq!(read(0, 0, 0), Some(Duration::ZERO));
    }

    #[cfg(target_os = "linux")]
    fn zeroed() -> libc::timespec {
        // SAFETY: all-zero bytes are a valid `timespec`.
        unsafe { std::mem::zeroed() }
    }
}
