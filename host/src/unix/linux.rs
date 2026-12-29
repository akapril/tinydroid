//! What only Linux says about this process, or does for it.

/// The program's own code and that of the C library: what starting up has mapped goes, what is used comes back.
pub fn own() {
    for l in std::fs::read_to_string("/proc/self/maps").unwrap_or_default().lines() { let w: Vec<&str> = l.split_whitespace().collect(); if w.len() > 5 && w[5].starts_with('/') && !w[1].contains('w') { if let Some((a, e)) = w[0].split_once('-') { if let (Ok(a), Ok(e)) = (usize::from_str_radix(a, 16), usize::from_str_radix(e, 16)) { exact(a, e - a); if w[1].contains('x') { super::area::note(a, e - a); unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } } } } }
}
/// Linux maps sixteen pages of a file for every one that is touched, if it has them at hand. Most of
/// them are never looked at, but they count as ours, and dropping them does not help for long. What
/// userfaultfd watches is mapped page by page. So this asks for a kind of watching that does nothing
/// else (Linux 6.7; before that everything stays as it is).
pub fn exact(a: usize, n: usize) {
    use std::sync::atomic::*;
    static FD: AtomicI32 = AtomicI32::new(-1);
    if FD.load(Ordering::Relaxed) == -1 {
        // only for faults of this program itself: that needs no privileges
        let f = unsafe { libc::syscall(libc::SYS_userfaultfd, libc::O_CLOEXEC | 1) } as i32;
        let mut api = [0xaau64, 1 << 15, 0];
        FD.store(if f >= 0 && unsafe { libc::ioctl(f, 0xc018_aa3f, api.as_mut_ptr()) } == 0 { f } else { -2 }, Ordering::Relaxed);
    }
    let f = FD.load(Ordering::Relaxed);
    if f >= 0 { let mut r = [a as u64, n.next_multiple_of(super::grain()) as u64, 2, 0]; unsafe { libc::ioctl(f, 0xc020_aa00, r.as_mut_ptr()); } }
}
/// KiB in memory, and what of it is pages of files
pub fn resident() -> (u64, u64) { let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default(); let mut w = s.split(' ').skip(1).map(|v| v.parse::<u64>().unwrap_or(0) * (super::grain() as u64 >> 10)); let (r, f) = (w.next().unwrap_or(0), w.next().unwrap_or(0)); (r, f.saturating_sub(code() as u64 >> 10)) }
/// Memory with translated code, which counts as a file
#[cfg(target_arch = "x86_64")]
fn code() -> usize { tinydroid_core::a64::jit::held() + tinydroid_core::dj::held() }
#[cfg(not(target_arch = "x86_64"))]
fn code() -> usize { 0 }
/// What the process has for itself, and pages of files; in KiB
pub fn shown() -> (u64, u64) { let (r, f) = resident(); (r.saturating_sub(f), f) }
/// The most that was resident at any time, in KiB
pub fn most() -> u64 { std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().split(' ').next()?.parse().ok())).unwrap_or(0) }
/// Resident, proportional, private and written, of files; in KiB
pub fn usage() -> (u64, u64, u64, u64) {
    let s = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let g = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0);
    (g("Rss:"), g("Pss:"), g("Private_Dirty:"), g("Pss_File:"))
}
/// Bytes that this process has made the kernel write to a disk, now or soon. It goes on counting over `again`.
pub fn written() -> u64 { let s = std::fs::read_to_string("/proc/self/io").unwrap_or_default(); let g = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0); g("write_bytes:").saturating_sub(g("cancelled_write_bytes:")) }
/// The mappings that hold most resident memory.
pub fn maps() {
    let s = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let mut v: std::collections::HashMap<String, [u64; 3]> = Default::default();
    let mut cur = String::new();
    for l in s.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.len() >= 5 && w[0].contains('-') && w[1].len() == 4 { cur = w.get(5).map_or("(anonymous)".into(), |x| x.rsplit('/').next().unwrap().to_string()); }
        else if w.len() >= 2 { let n = w[1].parse().unwrap_or(0); let e = v.entry(cur.clone()).or_default(); match w[0] { "Rss:" => e[0] += n, "Size:" => e[1] += n, "Private_Dirty:" => e[2] += n, _ => {} } }
    }
    let mut v: Vec<_> = v.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1[0]));
    for (n, r) in v.iter().take(18) { println!("    {:>7} KiB resident ({:>6} dirty) of {:>7}  {n}", r[0], r[2], r[1]); }
}
/// How the languages of this computer are set: the best one first, and the one for dates and numbers
pub fn chosen() -> (Vec<String>, String) {
    let of = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default().split('.').next().unwrap().replace('_', "-");
    let main = of(&["LC_ALL", "LC_MESSAGES", "LANG"]);
    let mut v = vec![main.clone()];
    if main != "C" && !main.is_empty() { v.splice(0..0, std::env::var("LANGUAGE").unwrap_or_default().split(':').map(|l| l.replace('_', "-"))); }
    (v, of(&["LC_ALL", "LC_TIME", "LANG"]))
}
/// This program, whatever has become of its file
pub fn me() -> std::path::PathBuf { "/proc/self/exe".into() }
/// An error of the system as Android knows it
#[inline(always)]
pub fn errno(e: i32) -> i32 { e }
/// What was written to this file is on the disk when this comes back.
pub fn sync(fd: i32) { unsafe { libc::fdatasync(fd); } }
/// The disk is told to begin; nobody waits for it.
pub fn soon(fd: i32) { unsafe { libc::sync_file_range(fd, 0, 0, 2); } }
/// Every process of this computer, and who has started it
pub fn family() -> Vec<(u32, u32)> {
    let mut all: Vec<(u32, u32)> = vec![];
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(p) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if let Some(q) = std::fs::read_to_string(format!("/proc/{p}/stat")).ok().and_then(|x| x.rsplit(") ").next()?.split(' ').nth(1)?.parse().ok()) { all.push((p, q)); }
    }
    all
}
/// Memory that only this process uses, in KiB
pub fn takes(p: u32) -> Option<u64> {
    // what is in memory for this process alone; where that file is closed to us, what does not come from files or is shared by name
    if let Ok(m) = std::fs::read_to_string(format!("/proc/{p}/smaps_rollup")) { let n: u64 = m.lines().filter(|l| l.starts_with("Private_")).filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).sum(); if !m.is_empty() { return Some(n); } }
    let m = std::fs::read_to_string(format!("/proc/{p}/statm")).ok()?;
    let mut v = m.split(' ').skip(1).map(|x| x.parse::<u64>().unwrap_or(0));
    let (r, s) = (v.next()?, v.next()?);
    Some((r - s.min(r)) * (super::grain() as u64 >> 10))
}
