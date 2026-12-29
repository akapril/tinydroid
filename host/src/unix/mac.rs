//! What only macOS says about this process, or does for it.
use std::ffi::{c_char, c_void, CStr};

/// (what starting up has mapped is not counted as ours here, and files come page by page anyway)
pub fn own() {}
pub fn exact(_a: usize, _n: usize) {}
/// What the system has written down about a process of this user
fn use_of(pid: i32) -> Option<libc::rusage_info_v4> { unsafe { let mut r: libc::rusage_info_v4 = std::mem::zeroed(); (libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, &mut r as *mut _ as *mut libc::rusage_info_t) == 0).then_some(r) } }
fn mine() -> libc::rusage_info_v4 { use_of(std::process::id() as i32).unwrap_or(unsafe { std::mem::zeroed() }) }
/// KiB in memory, and what of it is pages of files: the rest of what is not on the bill of this process
pub fn resident() -> (u64, u64) { let u = mine(); (u.ri_resident_size >> 10, u.ri_resident_size.saturating_sub(u.ri_phys_footprint) >> 10) }
/// What the process has for itself (this is what the Activity Monitor calls memory), and pages of files; in KiB
pub fn shown() -> (u64, u64) { let u = mine(); (u.ri_phys_footprint >> 10, u.ri_resident_size.saturating_sub(u.ri_phys_footprint) >> 10) }
/// The most that it had for itself at any time, in KiB
pub fn most() -> u64 { mine().ri_lifetime_max_phys_footprint >> 10 }
/// Resident, proportional, private and written, of files; in KiB. (Nobody says here who shares what, so the first two are the same)
pub fn usage() -> (u64, u64, u64, u64) { let u = mine(); let (r, own) = (u.ri_resident_size >> 10, u.ri_phys_footprint >> 10); (r, r, own, r.saturating_sub(own)) }
/// Bytes that this process has made the system write to a disk. It goes on counting over `again`.
pub fn written() -> u64 { mine().ri_diskio_byteswritten }
pub fn maps() { println!("    vmmap {} says what is mapped", std::process::id()); }

/// How the languages of this computer are set: the best one first, and the one for dates and numbers. The system settings say it; a terminal passes on one of them at most.
pub fn chosen() -> (Vec<String>, String) {
    let env = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default().split('.').next().unwrap().replace('_', "-");
    let all = env(&["LC_ALL"]);
    if !all.is_empty() { return (vec![all.clone()], all); }
    settings().unwrap_or_else(|| (vec![env(&["LC_MESSAGES", "LANG"])], env(&["LC_TIME", "LANG"])))
}
/// (the library is asked for by name when it is needed, so nothing of Apple's is needed to build this program)
fn settings() -> Option<(Vec<String>, String)> {
    type P = *const c_void;
    unsafe {
        let lib = libc::dlopen(c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation".as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() { return None; }
        macro_rules! f { ($n:literal) => { { let p = libc::dlsym(lib, $n.as_ptr()); if p.is_null() { return None; } std::mem::transmute(p) } } }
        let copy: unsafe extern "C" fn() -> P = f!(c"CFLocaleCopyPreferredLanguages");
        let count: unsafe extern "C" fn(P) -> isize = f!(c"CFArrayGetCount");
        let at: unsafe extern "C" fn(P, isize) -> P = f!(c"CFArrayGetValueAtIndex");
        let now: unsafe extern "C" fn() -> P = f!(c"CFLocaleCopyCurrent");
        let name: unsafe extern "C" fn(P) -> P = f!(c"CFLocaleGetIdentifier");
        let text: unsafe extern "C" fn(P, *mut c_char, isize, u32) -> u8 = f!(c"CFStringGetCString");
        let free: unsafe extern "C" fn(P) = f!(c"CFRelease");
        // UTF-8; behind an @ stands how somebody wants his calendar
        let say = |s: P| { let mut b = [0 as c_char; 128]; if s.is_null() || text(s, b.as_mut_ptr(), 128, 0x0800_0100) == 0 { return String::new(); } CStr::from_ptr(b.as_ptr()).to_string_lossy().split('@').next().unwrap().replace('_', "-") };
        let (l, here) = (copy(), now());
        if l.is_null() || here.is_null() { return None; }
        let v: Vec<String> = (0..count(l)).map(|i| say(at(l, i))).filter(|s| !s.is_empty()).collect();
        let region = say(name(here));
        free(l);
        free(here);
        (!v.is_empty()).then_some((v, region))
    }
}
/// This program
pub fn me() -> std::path::PathBuf { std::env::current_exe().unwrap_or_else(|_| std::env::args_os().next().unwrap_or_default().into()) }
/// An error of the system as Android knows it: up to 34 most of them have the same number everywhere.
pub fn errno(e: i32) -> i32 {
    // from 35 on, in the order of their numbers here
    const L: [u8; 72] = [
        /* EAGAIN */ 11, /* EINPROGRESS */ 115, /* EALREADY */ 114, /* ENOTSOCK */ 88, /* EDESTADDRREQ */ 89, /* EMSGSIZE */ 90, /* EPROTOTYPE */ 91, /* ENOPROTOOPT */ 92, /* EPROTONOSUPPORT */ 93, /* ESOCKTNOSUPPORT */ 94,
        /* ENOTSUP */ 95, /* EPFNOSUPPORT */ 96, /* EAFNOSUPPORT */ 97, /* EADDRINUSE */ 98, /* EADDRNOTAVAIL */ 99, /* ENETDOWN */ 100, /* ENETUNREACH */ 101, /* ENETRESET */ 102, /* ECONNABORTED */ 103, /* ECONNRESET */ 104,
        /* ENOBUFS */ 105, /* EISCONN */ 106, /* ENOTCONN */ 107, /* ESHUTDOWN */ 108, /* ETOOMANYREFS */ 109, /* ETIMEDOUT */ 110, /* ECONNREFUSED */ 111, /* ELOOP */ 40, /* ENAMETOOLONG */ 36, /* EHOSTDOWN */ 112,
        /* EHOSTUNREACH */ 113, /* ENOTEMPTY */ 39, /* EPROCLIM */ 11, /* EUSERS */ 87, /* EDQUOT */ 122, /* ESTALE */ 116, /* EREMOTE */ 66, 5, 5, 5,
        5, 5, /* ENOLCK */ 37, /* ENOSYS */ 38, 5, 5, 5, 5, 5, /* EOVERFLOW */ 75,
        5, 5, 5, 5, /* ECANCELED */ 125, /* EIDRM */ 43, /* ENOMSG */ 42, /* EILSEQ */ 84, /* ENOATTR */ 61, /* EBADMSG */ 74,
        /* EMULTIHOP */ 72, /* ENODATA */ 61, /* ENOLINK */ 67, /* ENOSR */ 63, /* ENOSTR */ 60, /* EPROTO */ 71, /* ETIME */ 62, /* EOPNOTSUPP */ 95, 5, /* ENOTRECOVERABLE */ 131, /* EOWNERDEAD */ 130, 5,
    ];
    match e { /* EDEADLK */ 11 => 35, 0..=34 => e, 35.. => L.get(e as usize - 35).map_or(5, |x| *x as i32), _ => 5 }
}
/// What was written to this file is on the disk when this comes back: `fsync` alone leaves it in the memory of the disk.
pub fn sync(fd: i32) { unsafe { if libc::fcntl(fd, libc::F_FULLFSYNC) < 0 { libc::fsync(fd); } } }
/// The disk gets it.
pub fn soon(fd: i32) { unsafe { libc::fsync(fd); } }

/// Every process that this user may see, and who has started it
pub fn family() -> Vec<(u32, u32)> {
    let mut l = vec![0i32; 1024];
    loop {
        // (the size goes in in bytes, and a number of processes comes back)
        let n = unsafe { libc::proc_listallpids(l.as_mut_ptr() as *mut c_void, (l.len() * 4) as i32) }.max(0) as usize;
        if n < l.len() { l.truncate(n); break; }
        l.resize(l.len() * 2, 0);
    }
    l.into_iter().filter_map(|p| Some((p as u32, parent(p)? as u32))).collect()
}
/// Memory that only this process uses, in KiB
pub fn takes(pid: u32) -> Option<u64> { use_of(pid as i32).map(|u| u.ri_phys_footprint >> 10) }
pub fn parent(pid: i32) -> Option<i32> {
    unsafe {
        let mut i: libc::proc_bsdinfo = std::mem::zeroed();
        let n = std::mem::size_of_val(&i) as i32;
        (libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut i as *mut _ as *mut c_void, n) == n).then_some(i.pbi_ppid as i32)
    }
}
/// The file of the program that runs there
pub fn program(pid: i32) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut b = vec![0u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid, b.as_mut_ptr() as *mut c_void, b.len() as u32) };
    if n <= 0 { return None; }
    b.truncate(n as usize);
    Some(std::ffi::OsString::from_vec(b).into())
}
/// The files that this process has open
pub fn handles() -> Vec<i32> {
    // a number and a kind for each
    let mut l = vec![[0i32; 2]; 256];
    loop {
        let n = unsafe { libc::proc_pidinfo(std::process::id() as i32, libc::PROC_PIDLISTFDS, 0, l.as_mut_ptr() as *mut c_void, (l.len() * 8) as i32) }.max(0) as usize / 8;
        if n < l.len() { l.truncate(n); return l.into_iter().map(|x| x[0]).collect(); }
        l.resize(l.len() * 2, [0; 2]);
    }
}
