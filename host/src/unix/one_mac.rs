//! The claim of the device (crate::one) on macOS: two locks on files that every user of the computer can open, that only the system can put others in the place of, and that nobody else has a use
//! for a lock on. The kernel lets go of them when the process ends, however it ends. As on Linux (one.rs) one of them (fcntl) belongs to the process, so nobody can pass it on, but it goes when
//! the process closes the same file anywhere else; the other one (flock) belongs to the open file and lasts until `look` has got the first one back.
//! They are on two files, because here both kinds are in one list: on the same file a process would stand in its own way. The second one, on a file of the system that may only be read, decides.
//! The first one needs a file that anybody may open for writing, /dev/zero; if the system has no locks for that, it has none for anybody, and the second one has to do.
use super::{grain, handles, parent, program, sock};
use crate::one::Claim;
use std::ffi::CStr;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::*;
use std::sync::Mutex;

/// The same for ever: a version that looks elsewhere would run beside this one. The first one for fcntl, the second one for flock
const NODES: [(&CStr, bool); 2] = [(c"/dev/zero", true), (c"/System/Library/CoreServices/SystemVersion.plist", false)];
/// What is locked: the second file, and the first one where that can be. They stay open for as long as this process is the device.
static HELD: Mutex<Option<(i32, i32)>> = Mutex::new(None);
fn last() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(5) }
fn open(k: usize) -> i32 { unsafe { libc::open(NODES[k].0.as_ptr(), if NODES[k].1 { libc::O_RDWR } else { libc::O_RDONLY } | libc::O_CLOEXEC) } }
fn whole() -> libc::flock { let mut l: libc::flock = unsafe { std::mem::zeroed() }; (l.l_type, l.l_whence) = (libc::F_WRLCK as _, libc::SEEK_SET as _); l }
/// Somebody else has it
fn taken(e: i32) -> bool { e == libc::EAGAIN || e == libc::EACCES }
/// Get this lock. Whoever has it already gets it again. 0, or why not
fn lock(s: i32, k: usize) -> i32 { if unsafe { if NODES[k].1 { libc::fcntl(s, libc::F_SETLK, &whole()) } else { libc::flock(s, libc::LOCK_EX | libc::LOCK_NB) } } == 0 { 0 } else { last() } }
fn number(s: i32) -> Option<(u64, u64)> { unsafe { let mut m: libc::stat = std::mem::zeroed(); (libc::fstat(s, &mut m) == 0).then_some((m.st_dev as u64, m.st_ino as u64)) } }
/// Which file is there now?
fn here(k: usize) -> Option<(u64, u64)> { std::fs::metadata(NODES[k].0.to_str().ok()?).ok().map(|m| (m.dev(), m.ino())) }
/// Is it the one that all of the computer sees? It has to belong to the system, and to lie in the file system in which the system has it: whoever wants another one there has to be root.
fn common(s: i32, k: usize) -> bool {
    unsafe {
        let (mut m, mut v): (libc::stat, libc::statfs) = (std::mem::zeroed(), std::mem::zeroed());
        if libc::fstat(s, &mut m) != 0 || libc::fstatfs(s, &mut v) != 0 || m.st_uid != 0 { return false; }
        let (kind, at) = (CStr::from_ptr(v.f_fstypename.as_ptr()), CStr::from_ptr(v.f_mntonname.as_ptr()));
        if NODES[k].1 { m.st_mode as u32 & 0o170000 == 0o020000 && kind == c"devfs" && at == c"/dev" } else { m.st_mode as u32 & 0o170022 == 0o100000 && at == c"/" }
    }
}
/// Nobody reads there, so where one would go on in the open file says whose it is: a process that replaces itself with the next app (`again`) finds its own number there. What somebody else has
/// passed on has another one.
fn place() -> i64 { std::process::id() as i64 * grain() as i64 }
fn mark(s: i32) { unsafe { libc::lseek(s, place(), libc::SEEK_SET); } }
fn marked(s: i32) -> bool { unsafe { libc::lseek(s, 0, libc::SEEK_CUR) == place() } }
fn why(k: usize, e: i32) -> Claim { Claim::Unknown(format!("{}: {}", NODES[k].0.to_string_lossy(), std::io::Error::from_raw_os_error(e))) }
pub fn claim() -> Claim {
    let mut held = HELD.lock().unwrap();
    let Some(there) = here(1) else { return why(1, last()) };
    // if this process has replaced itself, it has the second one already
    let own = held.map(|h| h.0).filter(|s| number(*s) == Some(there)).or_else(|| handles().into_iter().find(|s| number(*s) == Some(there) && marked(*s)));
    let s = own.unwrap_or_else(|| open(1));
    if s < 0 { return why(1, last()); }
    sock::alone(s);
    let e = lock(s, 1);
    if e != 0 { sock::close(s); *held = None; return if taken(e) { Claim::Taken } else { why(1, e) }; }
    if !common(s, 1) { sock::close(s); *held = None; return Claim::Unknown(format!("{} is not that of the computer here", NODES[1].0.to_string_lossy())); }
    // the first one went when the process replaced itself; meanwhile nobody got past the second one
    let z = held.map(|h| h.1).filter(|z| *z >= 0 && number(*z) == here(0)).unwrap_or_else(|| open(0));
    if z >= 0 && (taken(lock(z, 0)) || !common(z, 0)) { sock::close(z); sock::close(s); *held = None; return Claim::Taken; }
    mark(s);
    *held = Some((s, z));
    if own.is_some() { Claim::Heir } else { Claim::New }
}
/// This process is about to replace itself, and keeps the second one.
pub fn keep() { if let Some((s, _)) = *HELD.lock().unwrap() { if number(s).is_some_and(|n| Some(n) == here(1)) { mark(s); super::inherit(s); } } }
/// Is it still there, or here again? It can go away by mistake once, not twice.
pub fn look() -> bool {
    static LOST: AtomicBool = AtomicBool::new(false);
    let held = *HELD.lock().unwrap();
    let mine = |s: i32, k: usize| number(s).is_some_and(|n| Some(n) == here(k)) && !taken(lock(s, k)) && common(s, k);
    held.is_some_and(|(s, z)| mine(s, 1) && (z < 0 || mine(z, 0))) || !LOST.swap(true, Ordering::Relaxed) && matches!(claim(), Claim::New | Claim::Heir)
}
/// The process that has it, as far as the first lock says it. (Not for the device itself: it would lose a lock by closing the file)
pub fn whose() -> Option<i32> {
    let (s, mut l) = (open(0), whole());
    if s < 0 { return None; }
    let r = unsafe { libc::fcntl(s, libc::F_GETLK, &mut l) };
    sock::close(s);
    (r == 0 && l.l_type != libc::F_UNLCK as i16 && l.l_pid > 0).then_some(l.l_pid)
}
/// Has the device started this process, with this same program? Or has a program of an app that it has started: those may start others, too, and all of them up to the device are this
/// same program.
pub fn child() -> bool {
    let file = |p: i32| std::fs::metadata(program(p)?).ok().map(|m| (m.dev(), m.ino()));
    let Some(me) = file(std::process::id() as i32) else { return false };
    let up: Vec<i32> = std::iter::successors(Some(std::os::unix::process::parent_id() as i32), |p| parent(*p)).take_while(|p| *p > 1 && file(*p) == Some(me)).collect();
    // (where only the second lock can be had nobody says who has it: then somebody has to have it, at least)
    !up.is_empty() && match whose() { Some(p) => up.contains(&p), None => { let s = open(1); let e = if s < 0 { 0 } else { let e = lock(s, 1); sock::close(s); e }; taken(e) } }
}
