//! Memory that the guest maps, where area.rs does not fit: programs for Android count in pages of 4 KiB, but a Mac has pages of 16 KiB, and so do some computers with Linux on ARM64.
//! The system can only map and protect whole pages of its own. So this keeps a table of what the guest has, by its own small pages, and
//! - a large page is there as long as the guest has something in it, and may be used in every way in which any of it may be: the guest meets a fault less than on a phone, never one more;
//! - what of a file does not begin and end with large pages is read into memory of nobody instead of being mapped. Only what is to be written back to the file has to be mapped, and if that is
//!   not possible the guest hears that this file can't be mapped.
//! It also asks for nothing that only Linux has. Nothing is packed here (cold.rs), so nobody else has to know where the mappings are.
use super::grain;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex, MutexGuard};

/// What the guest takes for a page
const SMALL: usize = 4096;
#[derive(Clone)]
enum What { /* memory of nobody */ Own, /* a file, or what was read from it; nobody else sees what is written there */ File, /* others see it: the file, and where in it that is */ Shared(Arc<OwnedFd>, u64) }
#[derive(Clone)]
struct M { end: usize, prot: i32, what: What }
type Table = BTreeMap<usize, M>;
static MAPS: Mutex<Table> = Mutex::new(BTreeMap::new());
fn table() -> MutexGuard<'static, Table> { MAPS.lock().unwrap() }
fn up(n: usize) -> usize { n.next_multiple_of(SMALL) }
/// Where the large page of an address begins, and the first one that begins there or behind it
fn floor(a: usize) -> usize { a & !(grain() - 1) }
fn ceil(a: usize) -> usize { a.next_multiple_of(grain()) }
fn last() -> i32 { super::fs::last() }

/// What lies in [a, e), and where it begins
fn within(t: &Table, a: usize, e: usize) -> impl Iterator<Item = (usize, &M)> { t.range(..a).next_back().filter(move |x| x.1.end > a).into_iter().chain(t.range(a..e.max(a))).map(|x| (*x.0, x.1)) }
fn cut(m: &M, from: usize, a: usize, e: usize) -> M { M { end: e, prot: m.prot, what: match &m.what { What::Shared(f, o) => What::Shared(f.clone(), o + (a - from) as u64), w => w.clone() } } }
/// Cut [a, e) out of the table; the pieces that were inside are returned.
fn carve(t: &mut Table, a: usize, e: usize) -> Vec<(usize, M)> {
    let l: Vec<(usize, M)> = within(t, a, e).map(|(k, m)| (k, m.clone())).collect();
    l.into_iter().map(|(k, m)| {
        t.remove(&k);
        if k < a { t.insert(k, cut(&m, k, k, a)); }
        if m.end > e { t.insert(e, cut(&m, k, e, m.end)); }
        let (x, y) = (k.max(a), m.end.min(e));
        (x, cut(&m, k, x, y))
    }).collect()
}
/// Memory of nobody that lies side by side and may be used in the same way is one piece, as for Linux: a program may give it back or let it grow as a whole, however it came to be.
fn join(t: &mut Table, a: usize, e: usize) {
    let l: Vec<usize> = t.range(..a).next_back().into_iter().chain(t.range(a..=e)).filter(|x| matches!(x.1.what, What::Own)).map(|x| *x.0).collect();
    let mut at = usize::MAX;
    for k in l { let (end, prot) = (t[&k].end, t[&k].prot); if t.get(&at).is_some_and(|m| m.end == k && m.prot == prot) { t.remove(&k); t.get_mut(&at).unwrap().end = end; } else { at = k; } }
}
/// Is all of [a, e) memory that the guest has mapped itself? Nothing else may be changed by it.
fn all(t: &Table, a: usize, e: usize) -> bool { let mut at = a; for (k, m) in within(t, a, e) { if k > at { return false; } at = m.end; } at >= e }
/// Has the guest something in the large page at `p`, and what may it do there?
fn rights(t: &Table, p: usize) -> Option<i32> { within(t, p, p + grain()).map(|x| x.1.prot).reduce(|a, b| a | b) }

unsafe fn real(a: usize, n: usize, prot: i32, flags: i32, fd: i32, off: u64) -> Result<usize, i32> { let p = libc::mmap(a as *mut _, n, prot, flags | libc::MAP_NORESERVE, fd, off as i64); if p == libc::MAP_FAILED { Err(last()) } else { Ok(p as usize) } }
/// New pages, all zeros, in the place of whatever was there
unsafe fn fresh(a: usize, n: usize, prot: i32) -> Result<usize, i32> { real(a, n, prot, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) }
fn protect(a: usize, n: usize, prot: i32) { unsafe { libc::mprotect(a as *mut _, n, prot); } }
/// These large pages have changed owners in part: those in which nothing is left go, the others may be used as the table says.
fn settle(t: &Table, l: impl IntoIterator<Item = usize>) { let l: BTreeSet<usize> = l.into_iter().collect(); for p in l { match rights(t, p) { Some(r) => protect(p, grain(), r), None => unsafe { libc::munmap(p as *mut _, grain()); } } } }
/// The large pages at both ends of [a, e), as far as something else can lie in them
fn ends(a: usize, e: usize) -> impl Iterator<Item = usize> { [(a, floor(a)), (e, floor(e))].into_iter().filter(|x| x.0 != x.1).map(|x| x.1) }
/// The bytes of a file from `off` on, and zeros behind its end
unsafe fn pour(fd: i32, a: usize, n: usize, off: u64) -> Result<(), i32> {
    // On Darwin a partial page can still be a private mapping of this very file.
    // Faulting it in during pread can block forever. Touch it only after pread returns.
    #[cfg(target_os = "macos")]
    let mut buf = vec![0u8; n.min(64 * 1024)];
    let mut k = 0;
    while k < n {
        #[cfg(target_os = "macos")]
        let r = libc::pread(fd, buf.as_mut_ptr().cast(), (n - k).min(buf.len()), (off + k as u64) as i64);
        #[cfg(not(target_os = "macos"))]
        let r = libc::pread(fd, (a + k) as *mut _, n - k, (off + k as u64) as i64);
        if r < 0 { let e = last(); if e == 4 { continue; } return Err(e); }
        if r == 0 { break; }
        #[cfg(target_os = "macos")]
        std::ptr::copy_nonoverlapping(buf.as_ptr(), (a + k) as *mut u8, r as usize);
        k += r as usize;
    }
    std::ptr::write_bytes((a + k) as *mut u8, 0, n - k);
    Ok(())
}
/// Get the large pages of [a, e) that nobody has yet, at this very address. Somebody else in this program may be there: then not.
unsafe fn claim(t: &Table, a: usize, e: usize) -> Result<(), i32> {
    let (mut p, mut got) = (floor(a), vec![]);
    while p < ceil(e) {
        // (only the first and the last one can belong to the guest already)
        if rights(t, p).is_some() { p += grain(); continue; }
        let mut q = p + grain();
        while q < ceil(e) && (q + grain() < ceil(e) || rights(t, q).is_none()) { q += grain(); }
        let r = real(p, q - p, 0, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        if r != Ok(p) { if let Ok(r) = r { libc::munmap(r as *mut _, q - p); } for (p, n) in got { libc::munmap(p as *mut _, n); } return Err(17); }
        got.push((p, q - p));
        p = q;
    }
    Ok(())
}

/// `flags`: those of Linux. `fd`: a file, already checked for what is asked
pub fn mmap(a: u64, n: usize, prot: i32, flags: i32, fd: Option<i32>, off: u64) -> Result<u64, i32> {
    let (a, n, g) = (a as usize, up(n), grain());
    if n == 0 || off as usize % SMALL != 0 { return Err(22); }
    let shared = fd.is_some() && flags & 1 != 0;
    let what = match fd {
        None => What::Own,
        Some(f) if shared => { let d = unsafe { libc::fcntl(f, libc::F_DUPFD_CLOEXEC, 0) }; if d < 0 { return Err(last()); } What::Shared(Arc::new(unsafe { OwnedFd::from_raw_fd(d) }), off) }
        Some(_) => What::File,
    };
    let kind = if shared { libc::MAP_SHARED } else { libc::MAP_PRIVATE } | if fd.is_none() { libc::MAP_ANONYMOUS } else { 0 };
    let mut t = table();
    if flags & 0x10_0010 == 0 {
        // anywhere: a file begins as far behind a large page in memory as it does in itself
        let d = if fd.is_some() { off as usize % g } else { 0 };
        let p = unsafe { real(0, n + d, prot, kind, fd.unwrap_or(-1), off - d as u64)? } + d;
        t.insert(p, M { end: p + n, prot, what });
        join(&mut t, p, p + n);
        return Ok(p as u64);
    }
    if a % SMALL != 0 { return Err(22); }
    let e = a.checked_add(n).ok_or(12)?;
    // a fixed address must lie in what the guest has, or in empty space
    if flags & 0x10_0000 != 0 || !all(&t, a, e) { if within(&t, a, e).next().is_some() { return Err(17); } unsafe { claim(&t, a, e)?; } }
    // the large pages that this one has for itself, also those of which it needs only a part: they are mapped, if they can be
    let old = carve(&mut t, a, e);
    let fits = fd.is_none() || a % g == off as usize % g;
    let lo = if rights(&t, floor(a)).is_none() { floor(a) } else { ceil(a) };
    let hi = if rights(&t, floor(e - 1)).is_none() { ceil(e) } else { floor(e) };
    let back = |t: &mut Table, x: i32| { for (k, m) in old.iter() { t.insert(*k, m.clone()); } settle(t, (floor(a)..ceil(e)).step_by(g)); Err(x) };
    // what others see has to be the file itself; and what lies in one page with that can't be anything else
    let beside: Vec<usize> = ends(a, e).filter(|p| (*p < lo || *p >= hi) && rights(&t, *p).is_some()).collect();
    if shared && (!fits || lo > a || hi < e) || beside.iter().any(|p| within(&t, *p, p + g).any(|x| matches!(x.1.what, What::Shared(..)))) { return back(&mut t, 19); }
    unsafe {
        let (mut x, mut y) = (a, e);
        if lo < hi {
            let r = match fd { Some(f) if fits => real(lo, hi - lo, prot, kind | libc::MAP_FIXED, f, (off + lo as u64) - a as u64), Some(_) => fresh(lo, hi - lo, 3), None => fresh(lo, hi - lo, prot) };
            if let Err(r) = r { return back(&mut t, r); }
            if fits { (x, y) = (lo.max(a), hi.min(e)); }
        }
        // the rest is read, or cleared: in front of what is mapped and behind it, or all of it
        for p in &beside { protect(*p, g, 3); }
        let rest = if lo < hi && fits { [(a, x), (y, e)] } else { [(a, e), (e, e)] };
        for (x, y) in rest.into_iter().filter(|r| r.0 < r.1) {
            let r = match fd { Some(f) => pour(f, x, y - x, off + (x - a) as u64), None => { std::ptr::write_bytes(x as *mut u8, 0, y - x); Ok(()) } };
            if let Err(r) = r { return back(&mut t, r); }
        }
        t.insert(a, M { end: e, prot, what });
        if lo < hi && !fits { protect(lo, hi - lo, prot); }
        join(&mut t, a, e);
        settle(&t, ends(a, e));
    }
    Ok(a as u64)
}
fn free(t: &mut Table, a: usize, e: usize) {
    let mut l = vec![];
    for (k, m) in carve(t, a, e) {
        l.extend(ends(k, m.end));
        if ceil(k) < floor(m.end) { unsafe { libc::munmap(ceil(k) as *mut _, floor(m.end) - ceil(k)); } }
    }
    settle(t, l);
}
pub fn munmap(a: u64, n: usize) { free(&mut table(), a as usize, a as usize + up(n)); }
pub fn mprotect(a: u64, n: usize, p: i32) {
    let (a, e, mut t) = (a as usize, a as usize + up(n), table());
    if a == e { return; }
    if !all(&t, a, e) { eprintln!("mprotect of memory that is not the guest's: {a:x} {n:x}"); return; }
    for (k, m) in carve(&mut t, a, e) { t.insert(k, M { prot: p, ..m }); }
    if ceil(a) < floor(e) { protect(ceil(a), floor(e) - ceil(a), p); }
    join(&mut t, a, e);
    settle(&t, ends(a, e));
}
/// All of [a, a + o) goes to `to`, or to where there is room, and has n bytes there.
fn carry(a: u64, o: usize, n: usize, to: Option<u64>) -> Result<u64, i32> {
    let m = { let t = table(); let (x, m) = within(&t, a as usize, a as usize + o).next().ok_or(14)?; if m.end < a as usize + o { return Err(14); } cut(m, x, a as usize, a as usize + o) };
    let (at, fixed) = (to.unwrap_or(0), if to.is_some() { 0x10 } else { 0 });
    let p = match &m.what {
        What::Shared(f, off) => mmap(at, n, m.prot, 1 | fixed, Some(f.as_raw_fd()), *off)?,
        // where the rest of it would come from is not known any more
        What::File if n > o => return Err(12),
        w => {
            let p = mmap(at, n, 3, 2 | fixed, None, 0)?;
            if m.prot & 1 != 0 { unsafe { std::ptr::copy_nonoverlapping(a as usize as *const u8, p as usize as *mut u8, o.min(n)); } }
            mprotect(p, n, m.prot);
            // (it may have become a part of what lies next to it)
            if let What::File = w { let mut t = table(); for (k, m) in carve(&mut t, p as usize, p as usize + n) { t.insert(k, M { what: What::File, ..m }); } }
            p
        }
    };
    munmap(a, o);
    Ok(p)
}
pub fn mremap(a: u64, o: usize, n: usize, f: i32) -> Result<u64, i32> {
    let (o, n) = (up(o), up(n));
    if n == 0 || a as usize % SMALL != 0 { return Err(22); }
    if !all(&table(), a as usize, a as usize + o) { return Err(14); }
    if n <= o { munmap(a + n as u64, o - n); return Ok(a); }
    if f & 1 == 0 { return Err(12); }
    carry(a, o, n, None)
}
pub fn move_to(a: u64, o: usize, n: usize, to: u64) -> Result<u64, i32> {
    let (o, n) = (up(o), up(n));
    if n == 0 || (a | to) as usize % SMALL != 0 || a < to + n as u64 && to < a + o as u64 { return Err(22); }
    carry(a, o, n, Some(to))
}
/// [a, e), which is the guest's own and may be written to, becomes zeros and takes no memory any more.
fn empty(t: &Table, a: usize, e: usize, prot: i32) {
    let (lo, hi) = (ceil(a).min(e), floor(e).max(ceil(a).min(e)));
    unsafe {
        // (not with advice: what that does on Linux it does not do on a Mac, and a part of this may have been read from a file)
        if lo < hi && fresh(lo, hi - lo, prot).is_err() { protect(lo, hi - lo, 3); std::ptr::write_bytes(lo as *mut u8, 0, hi - lo); protect(lo, hi - lo, prot); }
        for (x, y) in [(a, lo), (hi, e)] { if x < y { protect(floor(x), grain(), 3); std::ptr::write_bytes(x as *mut u8, 0, y - x); } }
    }
    settle(t, ends(a, e));
}
/// Only what programs rely on: memory of their own that is not needed any more is zeros afterwards. ("Free whenever you need it" is now.) The rest is advice.
pub fn madvise(a: u64, n: usize, k: i32) {
    let (a, e, t) = (a as usize, a as usize + up(n), table());
    if !matches!(k, 4 | 8) || a % SMALL != 0 || !all(&t, a, e) { return; }
    for (k, m) in within(&t, a, e) { if let What::Own = m.what { empty(&t, k.max(a), m.end.min(e), m.prot); } }
}
pub fn zero(a: u64, n: usize) -> bool {
    let (a, e, t) = (a as usize, a as usize + n, table());
    if (a | e) % SMALL != 0 || !all(&t, a, e) || !within(&t, a, e).all(|(_, m)| matches!(m.what, What::Own) && m.prot & 3 == 3) { return false; }
    for (k, m) in within(&t, a, e) { empty(&t, k.max(a), m.end.min(e), m.prot); }
    true
}
/// Can all of this be read? Whoever tries finds out (trap.rs in the core).
pub fn mapped(a: u64, n: usize) -> bool {
    super::page::catch();
    (a & !(SMALL as u64 - 1)..a + n as u64).step_by(SMALL).all(|p| tinydroid_core::a64::trap::catch(|| unsafe { (p as usize as *const u8).read_volatile() }).is_some())
}

// ---- files for the device itself ----
/// Files that are only read, which the system can always read again
static FILES: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());
pub fn note(a: usize, n: usize) { FILES.lock().unwrap().insert(a, a + n.next_multiple_of(grain())); }
pub fn is_file(d: &[u8]) -> bool { let a = d.as_ptr() as usize; FILES.lock().unwrap().range(..=a).next_back().is_some_and(|x| a + d.len() <= *x.1) }
pub fn map(fd: i32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32> {
    let d = off as usize % grain();
    let p = unsafe { real(0, len + d, 1 | if write { 2 } else { 0 }, if shared && write { libc::MAP_SHARED } else { libc::MAP_PRIVATE }, fd, off - d as u64)? };
    if !write { note(p, len + d); }
    unsafe { libc::madvise(p as *mut _, len + d, libc::MADV_RANDOM); }
    Ok((p + d) as *mut u8)
}
pub fn unmap(p: *mut u8, len: usize) { let a = floor(p as usize); FILES.lock().unwrap().remove(&a); unsafe { libc::munmap(a as *mut _, len + (p as usize - a)); } }
/// The system takes the pages of files itself when it needs them, and does not count them as ours. What is free in the program's heap goes if there is time (`deep`).
pub fn reclaim(deep: bool, _most: u64) -> (usize, usize, bool) {
    #[cfg(target_os = "macos")]
    if deep { extern "C" { fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize; } unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); } }
    #[cfg(target_os = "linux")]
    if deep { unsafe { libc::malloc_trim(0); } }
    (0, 0, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    const S: usize = SMALL;
    fn file(n: usize) -> (std::fs::File, Vec<u8>) {
        static K: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("tinydroid-coarse-{}-{}", std::process::id(), K.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let v: Vec<u8> = (0..n).map(|k| (k / S * 7 + k % 251 + 1) as u8).collect();
        std::fs::write(&p, &v).unwrap();
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
        std::fs::remove_file(p).unwrap();
        (f, v)
    }
    fn at<'a>(a: u64, n: usize) -> &'a mut [u8] { unsafe { std::slice::from_raw_parts_mut(a as usize as *mut u8, n) } }
    /// As a library is loaded: a place for all of it, then its parts by small pages, a part of the last one cleared, and memory behind it
    #[test]
    fn library() {
        let _turn = crate::os::page::turn();
        let (f, v) = file(23 * S + 100);
        // its parts lie as far from each other in memory as in the file, one small page more, or two
        for d in 0..4 {
            let base = mmap(0, 40 * S, 0, 0x22, None, 0).unwrap();
            let p = |k: usize| base + (k * S) as u64;
            for (to, from, n, prot) in [(0, 0, 5, 1), (5 + d, 5, 9, 1), (14 + 2 * d, 14, 9, 3)] { assert_eq!(mmap(p(to), n * S, prot, 0x12, Some(f.as_raw_fd()), (from * S) as u64), Ok(p(to))); }
            assert_eq!(mmap(p(23 + 2 * d), 4 * S, 3, 0x32, None, 0), Ok(p(23 + 2 * d)));
            assert!(at(p(0), 5 * S) == &v[..5 * S] && at(p(5 + d), 9 * S) == &v[5 * S..14 * S] && at(p(14 + 2 * d), 9 * S) == &v[14 * S..23 * S], "shifted by {d}");
            assert!(at(p(23 + 2 * d), 4 * S).iter().all(|b| *b == 0));
            // nobody else sees what is written, not in the file and not next to it
            at(p(14 + 2 * d), 9 * S).fill(9);
            at(p(23 + 2 * d), 4 * S).fill(8);
            assert!(at(p(5 + d), 9 * S) == &v[5 * S..14 * S]);
            let mut b = vec![0; S]; unsafe { libc::pread(f.as_raw_fd(), b.as_mut_ptr() as *mut _, S, (14 * S) as i64); }
            assert!(b == v[14 * S..15 * S]);
            munmap(base, 40 * S);
            assert!(!mapped(base, S) && !mapped(p(24), S));
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn private_page_overlap() {
        let _turn = crate::os::page::turn();
        let g = grain();
        if g < 4 * S { return; }
        let (f, v) = file(3 * g);
        let base = mmap(0, 2 * g, 3, 0x22, None, 0).unwrap();
        let mid = base + g as u64;
        let start = mid - S as u64;
        assert_eq!(mmap(mid, g, 1, 0x12, Some(f.as_raw_fd()), g as u64), Ok(mid));
        // Cross into the untouched private page while reading from the same file page.
        assert_eq!(mmap(start, 2 * S, 3, 0x12, Some(f.as_raw_fd()), (g + S) as u64), Ok(start));
        assert!(at(start, 2 * S) == &v[g + S..g + 3 * S]);
        assert!(at(mid + S as u64, g - S) == &v[g + S..2 * g]);
        munmap(base, 2 * g);
        let mut bytes = vec![0; g];
        std::os::unix::fs::FileExt::read_exact_at(&f, &mut bytes, g as u64).unwrap();
        assert!(bytes == v[g..2 * g]);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn pour_in_parts() {
        use std::io::Seek;
        let (mut f, v) = file(35 * S + 17);
        let mut d = vec![7u8; 36 * S + 2];
        let a = d.as_mut_ptr() as usize + 1;
        unsafe { pour(f.as_raw_fd(), a, 36 * S, S as u64).unwrap(); }
        assert!(d[1..1 + v.len() - S] == v[S..]);
        assert!(d[1 + v.len() - S..=36 * S].iter().all(|b| *b == 0));
        assert_eq!((d[0], d[36 * S + 1], f.stream_position().unwrap()), (7, 7, 0));
        assert_eq!(unsafe { pour(-1, a, S, 0) }, Err(9));
    }
    /// What a file has behind its end is zeros
    #[test]
    fn end_of_a_file() {
        let _turn = crate::os::page::turn();
        let (f, v) = file(3 * S + 100);
        let a = mmap(0, 12 * S, 3, 0x22, None, 0).unwrap();
        at(a, 12 * S).fill(5);
        assert_eq!(mmap(a + S as u64, 4 * S, 3, 0x12, Some(f.as_raw_fd()), 0), Ok(a + S as u64));
        let d = at(a, 12 * S);
        assert!(d[..S].iter().all(|b| *b == 5) && d[S..4 * S + 100] == v[..] && d[4 * S + 100..5 * S].iter().all(|b| *b == 0) && d[5 * S..].iter().all(|b| *b == 5));
        munmap(a, 12 * S);
    }
    #[test]
    fn shared() {
        let _turn = crate::os::page::turn();
        let (mut f, _) = file(20 * S);
        let a = mmap(0, 6 * S, 3, 1, Some(f.as_raw_fd()), 3 * S as u64).unwrap();
        at(a, 4).copy_from_slice(b"here");
        let get = |o: usize| { let mut b = [0u8; 4]; unsafe { libc::pread(f.as_raw_fd(), b.as_mut_ptr() as *mut _, 4, o as i64); } b };
        assert_eq!(&get(3 * S), b"here");
        // it grows with its file, and is still that file
        let b = mremap(a, 6 * S, 12 * S, 1).unwrap();
        assert_eq!(&at(b, 4), b"here");
        at(b + 11 * S as u64, 4).copy_from_slice(b"more");
        assert_eq!(&get(14 * S), b"more");
        // half of it goes: what comes there instead must not end up in the file
        munmap(b, 2 * S);
        match mmap(b, S, 3, 0x32, None, 0) { Ok(p) => at(p, S).fill(1), Err(e) => assert!(grain() > S && e == 19) }
        assert_eq!(&get(3 * S), b"here");
        munmap(b, 12 * S);
        f.flush().unwrap();
    }
    #[test]
    fn rights_and_holes() {
        let _turn = crate::os::page::turn();
        let a = mmap(0, 16 * S, 3, 0x22, None, 0).unwrap();
        at(a, 16 * S).fill(7);
        mprotect(a, 16 * S, 0);
        assert!(!mapped(a, S));
        // one small page is opened: that one can be used
        mprotect(a + 5 * S as u64, S, 3);
        assert!(at(a + 5 * S as u64, S).iter().all(|b| *b == 7));
        mprotect(a, 16 * S, 3);
        // what is not needed any more is zeros, and only that
        madvise(a + S as u64, 9 * S, 4);
        let d = at(a, 16 * S);
        assert!(d[..S].iter().all(|b| *b == 7) && d[S..10 * S].iter().all(|b| *b == 0) && d[10 * S..].iter().all(|b| *b == 7));
        assert!(zero(a + 11 * S as u64, 2 * S) && d[10 * S] == 7 && d[11 * S..13 * S].iter().all(|b| *b == 0) && d[13 * S] == 7);
        // a hole, and something new in it, begins with zeros
        munmap(a + 13 * S as u64, 2 * S);
        assert!(!zero(a + 12 * S as u64, 2 * S));
        assert_eq!(mmap(a + 13 * S as u64, 2 * S, 3, 0x32, None, 0), Ok(a + 13 * S as u64));
        assert!(d[13 * S..15 * S].iter().all(|b| *b == 0) && d[15 * S] == 7);
        assert_eq!(mmap(a, S, 3, 0x10_0022, None, 0), Err(17));
        let b = mremap(a, 16 * S, 40 * S, 1).unwrap();
        assert!(at(b, S).iter().all(|b| *b == 7) && at(b + 16 * S as u64, 24 * S).iter().all(|b| *b == 0));
        let c = mmap(0, 50 * S, 0, 0x22, None, 0).unwrap();
        assert_eq!(move_to(b, 40 * S, 40 * S, c + S as u64), Ok(c + S as u64));
        assert!(at(c + S as u64, S).iter().all(|b| *b == 7) && !mapped(b, S));
        munmap(c, 50 * S);
        assert!(table().range(c as usize..c as usize + 50 * S).next().is_none());
    }
    /// Thousands of steps by chance, against what each small page has to hold
    #[test]
    fn chance() {
        let _turn = crate::os::page::turn();
        const N: usize = 64;
        let (f, v) = file(N * S);
        let base = mmap(0, N * S, 0, 0x22, None, 0).unwrap();
        // None: not there; otherwise what every byte is (0: zeros; 1000 + k: page k of the file), and what may be done with it
        let mut want: Vec<Option<(usize, i32)>> = vec![Some((0, 0)); N];
        let mut seed = 11u32;
        let mut next = |n: usize| { seed = seed.wrapping_mul(1103515245).wrapping_add(12345); (seed >> 16) as usize % n };
        for step in 0..6000 {
            let (k, n) = (next(N), 1 + next(12));
            let n = n.min(N - k);
            let p = base + (k * S) as u64;
            let there = want[k..k + n].iter().all(|w| w.is_some());
            let none = want[k..k + n].iter().all(|w| w.is_none());
            match next(6) {
                0 => { let prot = [0, 1, 3][next(3)]; if there || none { assert_eq!(mmap(p, n * S, prot, 0x32, None, 0), Ok(p), "{step}"); want[k..k + n].fill(Some((0, prot))); } }
                1 => { let (o, prot) = (next(N - n + 1), [1, 3][next(2)]); if there || none { assert_eq!(mmap(p, n * S, prot, 0x12, Some(f.as_raw_fd()), (o * S) as u64), Ok(p), "{step}"); for i in 0..n { want[k + i] = Some((1000 + o + i, prot)); } } }
                2 if none || next(3) == 0 => { munmap(p, n * S); want[k..k + n].fill(None); }
                3 if there => { let prot = [0, 1, 3][next(3)]; mprotect(p, n * S, prot); for w in &mut want[k..k + n] { w.as_mut().unwrap().1 = prot; } }
                4 => { if want[k].is_some_and(|w| w.1 & 2 != 0) { let c = 1 + next(200); at(p, S).fill(c as u8); want[k] = Some((c, want[k].unwrap().1)); } }
                _ => {}
            }
            for (i, w) in want.iter().enumerate() {
                let q = base + (i * S) as u64;
                match w {
                    Some((c, r)) if r & 1 != 0 => { let d = at(q, S); assert!(if *c >= 1000 { d == &v[(c - 1000) * S..(c - 999) * S] } else { d.iter().all(|b| *b as usize == *c) }, "step {step}, page {i}: {} for {c}", d[0]); }
                    _ => {}
                }
            }
        }
        munmap(base, N * S);
        assert!((0..N).all(|i| !mapped(base + (i * S) as u64, 1)));
    }
}
