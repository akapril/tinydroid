//! What the host needs from Linux and from macOS. On Linux with an x86-64 processor memory is packed and code is translated; everywhere else page.rs, area.rs and code.rs do not fit, and
//! plain.rs and coarse.rs, which ask for little, take their places.
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64")), path = "coarse.rs")]
mod area;
pub mod browser;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod code;
pub mod fs;
pub mod gl;
#[cfg_attr(not(target_os = "linux"), path = "link_mac.rs")]
pub mod link;
#[cfg_attr(not(target_os = "linux"), path = "one_mac.rs")]
pub mod one;
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64")), path = "plain.rs")]
pub mod page;
pub mod sock;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "mac.rs")]
mod sys;
use std::os::fd::AsRawFd;
pub use sys::*;
#[cfg(all(feature = "lazy", not(all(target_os = "linux", target_arch = "x86_64"))))]
compile_error!("the feature \"lazy\" is for Linux on x86-64");

/// How large a page of this computer is
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[inline(always)]
pub fn grain() -> usize { 4096 }
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn grain() -> usize {
    static G: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    match G.load(Relaxed) { 0 => { let g = (unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize).max(4096); G.store(g, Relaxed); g } g => g }
}

pub fn init() {
    // apps have hundreds of files open, and many systems let a program have a thousand unless it asks for more
    unsafe { let mut l: libc::rlimit = std::mem::zeroed(); if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < 32768 { for n in [32768, 10240] { l.rlim_cur = l.rlim_max.min(n); if libc::setrlimit(libc::RLIMIT_NOFILE, &l) == 0 { break; } } } }
    own();
    // (with translated code that is a part of getting it ready)
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    page::catch();
}
pub fn random(b: &mut [u8]) { use std::io::Read; std::fs::File::open("/dev/urandom").unwrap().read_exact(b).unwrap(); }
/// There is nothing here that seals something for a user: his files are his.
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
/// A file that nobody else can read
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { use std::io::Write; use std::os::unix::fs::OpenOptionsExt; let _ = std::fs::remove_file(p); std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?.write_all(b) }
/// Give the pages of mapped files back.
pub fn forget(d: &[u8]) { if !area::is_file(d) { return; } let a = (d.as_ptr() as usize).next_multiple_of(grain()); let e = (d.as_ptr() as usize + d.len()) & !(grain() - 1); if e > a { unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } }
/// Memory for translated code, for the whole program: 8 MiB are enough for everything that apps run often, only games get all of it.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn translate() -> Result<(), &'static str> { page::catch(); code::provide(64 << 20, std::env::var("TINYDROID_JIT").map_or(false, |v| v == "less"), page::guest().0) }
/// The same for code made from Java. Address space: how much of it may be used is up to the core.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn java_code() -> Result<tinydroid_core::dj::Space, &'static str> { page::catch(); code::java(64 << 20, 16 << 20) }
/// What the system says about the memory, for the log: nothing that is not known here
pub fn parts() -> String { String::new() }
/// What this computer calls its time zone, a line for each name, and minutes east of Greenwich in the last one (core/src/zone.rs)
pub fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").ok().and_then(|p| Some(p.to_str()?.split_once("zoneinfo/")?.1.to_string()));
    let v = [std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').rsplit("zoneinfo/").next().unwrap_or("").to_string()), link, std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()), east().map(|m| format!("{m:+}"))];
    v.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn east() -> Option<i32> { unsafe { let t = libc::time(std::ptr::null_mut()); let mut m: libc::tm = std::mem::zeroed(); if libc::localtime_r(&t, &mut m).is_null() { None } else { Some((m.tm_gmtoff / 60) as i32) } } }
/// The languages of this computer, the best one first
pub fn languages() -> String { let (v, region) = chosen(); tinydroid_core::machine::languages(&v, &region) }
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { None }
/// Seconds of work so far
pub fn cpu() -> f64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); (u.ru_utime.tv_sec + u.ru_stime.tv_sec) as f64 + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) as f64 / 1e6 } }
/// The same in ns, as exact as there is
pub fn spent() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// The same for this thread alone
pub fn alone() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// A whole file in memory, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    let f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let n = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    unsafe {
        let a = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        if a == libc::MAP_FAILED { return Err(format!("{p}: mmap")); }
        libc::madvise(a, n, libc::MADV_RANDOM);
        exact(a as usize, n);
        area::note(a as usize, n);
        #[cfg(feature = "lazy")]
        area::hide(a as usize, n);
        Ok(std::slice::from_raw_parts(a as *const u8, n))
    }
}
/// Start this program again in the same process, with other arguments.
pub fn again(args: &[String]) -> ! { use std::os::unix::process::CommandExt; one::keep(); let e = std::process::Command::new(me()).args(args).exec(); panic!("exec: {e}") }
/// A game runs: this process may take more of the computer than others. Not without asking somebody here.
pub fn game(_on: bool) {}
pub fn crowd() { sock::crowd(); }
/// Keep a socket open over `again`.
pub fn inherit(s: sock::Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, 0); } }
