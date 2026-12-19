//! Heap diagnostics (`--features diag`, never in a normal build).
//!
//! Counts the bytes Rust code has allocated, and logs every 5 s how many are
//! live, the highest so far, and how they split by size. Compare "live" with
//! `footprint` to tell data in use from memory the allocator kept.
//! `SPINWAVE_ALLOC=mi` uses mimalloc with immediate purging instead of the
//! system allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering::Relaxed};

struct Diag;

#[global_allocator]
static ALLOCATOR: Diag = Diag;

/// Upper bounds of the size classes logged.
const CLASSES: [usize; 6] = [256, 4096, 32 << 10, 256 << 10, 2 << 20, usize::MAX];
static LIVE: [AtomicI64; 6] = [const { AtomicI64::new(0) }; 6];
static TOTAL: AtomicI64 = AtomicI64::new(0);
static PEAK: AtomicI64 = AtomicI64::new(0);
static LOGGED_PEAK: AtomicI64 = AtomicI64::new(0);
/// 0 = not decided, 1 = system, 2 = mimalloc.
static CHOICE: AtomicU8 = AtomicU8::new(0);

extern "C" {
    fn pthread_self() -> *mut std::ffi::c_void;
    fn pthread_getname_np(
        thread: *mut std::ffi::c_void,
        name: *mut std::ffi::c_char,
        len: usize,
    ) -> std::ffi::c_int;
    fn write(fd: std::ffi::c_int, buf: *const std::ffi::c_void, len: usize) -> isize;
    fn getenv(name: *const std::ffi::c_char) -> *const std::ffi::c_char;
}

fn use_mimalloc() -> bool {
    match CHOICE.load(Relaxed) {
        0 => {
            // SAFETY: getenv with a C literal; it doesn't allocate. The first
            // allocation happens before any other thread exists.
            let mi = unsafe {
                let v = getenv(c"SPINWAVE_ALLOC".as_ptr());
                !v.is_null() && *v == b'm' as std::ffi::c_char
            };
            CHOICE.store(1 + u8::from(mi), Relaxed);
            mi
        }
        c => c == 2,
    }
}

/// Name the thread that pushed the heap to a new high. Runs inside `alloc`,
/// so it must not allocate.
fn log_peak(total: i64, size: usize) {
    use std::io::Write;
    let mut name = [0u8; 64];
    let mut line = [0u8; 160];
    let mut out = std::io::Cursor::new(&mut line[..]);
    // SAFETY: both buffers outlive the calls and their lengths are passed.
    unsafe {
        pthread_getname_np(pthread_self(), name.as_mut_ptr().cast(), name.len());
        let len = name.iter().position(|b| *b == 0).unwrap_or(0);
        let name = std::str::from_utf8(&name[..len]).unwrap_or("?");
        let _ = writeln!(
            out,
            "diag: new peak {} MB by {name:?} (+{size} B)",
            total >> 20
        );
        let len = out.position() as usize;
        write(2, line.as_ptr().cast(), len);
    }
}

fn count(size: usize, sign: i64) {
    let class = CLASSES.iter().position(|max| size <= *max).unwrap_or(5);
    LIVE[class].fetch_add(sign * size as i64, Relaxed);
    let total = TOTAL.fetch_add(sign * size as i64, Relaxed) + sign * size as i64;
    if sign > 0 {
        PEAK.fetch_max(total, Relaxed);
        let logged = LOGGED_PEAK.load(Relaxed);
        if total > logged + (3 << 20)
            && LOGGED_PEAK
                .compare_exchange(logged, total, Relaxed, Relaxed)
                .is_ok()
        {
            log_peak(total, size);
        }
    }
}

// SAFETY: every call goes to one allocator, fixed at the first allocation.
// `realloc` and `alloc_zeroed` use the defaults, built on these two.
unsafe impl GlobalAlloc for Diag {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size(), 1);
        if use_mimalloc() {
            mimalloc::MiMalloc.alloc(layout)
        } else {
            System.alloc(layout)
        }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(layout.size(), -1);
        if use_mimalloc() {
            mimalloc::MiMalloc.dealloc(ptr, layout)
        } else {
            System.dealloc(ptr, layout)
        }
    }
}

/// Start logging. Call first thing in `main`.
pub fn start() {
    /// `mi_option_purge_delay` in mimalloc.h.
    const PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;
    if use_mimalloc() {
        // SAFETY: sets one integer option.
        unsafe { libmimalloc_sys::mi_option_set(PURGE_DELAY, 0) };
    }
    let mb = |b: i64| b as f64 / (1 << 20) as f64;
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let by: Vec<String> = LIVE
            .iter()
            .map(|c| format!("{:.1}", mb(c.load(Relaxed))))
            .collect();
        eprintln!(
            "diag: live {:.1} MB, peak {:.1} MB; by size <=256B/4K/32K/256K/2M/more: {}",
            mb(TOTAL.load(Relaxed)),
            mb(PEAK.load(Relaxed)),
            by.join(" / ")
        );
    });
}
