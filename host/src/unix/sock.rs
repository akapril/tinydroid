//! Sockets on Linux and macOS. Nothing blocks; errors are Linux error numbers.
use std::os::fd::RawFd;
pub type Sock = RawFd;
type Addr = ([u8; 4], u16);
fn last() -> i32 { super::fs::last() }
fn sys(r: isize) -> Result<usize, i32> { if r < 0 { Err(last()) } else { Ok(r as usize) } }
fn addr(a: Addr) -> libc::sockaddr_in { let mut s: libc::sockaddr_in = unsafe { std::mem::zeroed() }; s.sin_family = libc::AF_INET as _; #[cfg(target_os = "macos")] { s.sin_len = 16; } s.sin_port = a.1.to_be(); s.sin_addr.s_addr = u32::from_ne_bytes(a.0); s }
fn back(a: &libc::sockaddr_in) -> Addr { (a.sin_addr.s_addr.to_ne_bytes(), u16::from_be(a.sin_port)) }
pub fn open(udp: bool) -> Result<Sock, i32> {
    let kind = if udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM };
    #[cfg(target_os = "linux")]
    let kind = kind | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    let s = sys(unsafe { libc::socket(libc::AF_INET, kind, 0) } as isize)? as Sock;
    // (writing to one that the other side has closed is an error here, not the end of the program)
    #[cfg(target_os = "macos")]
    unsafe { let on = 1i32; libc::fcntl(s, libc::F_SETFL, libc::O_NONBLOCK); libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC); libc::setsockopt(s, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, &on as *const _ as *const _, 4); }
    // whoever asks something in two pieces would wait for the answer to the first one before the second goes out
    if !udp { let on = 1i32; unsafe { libc::setsockopt(s, libc::IPPROTO_TCP, libc::TCP_NODELAY, &on as *const _ as *const _, 4); } }
    // Java's datagrams may always go to everybody in the network: that is how apps look for a server
    if udp { let on = 1i32; unsafe { libc::setsockopt(s, libc::SOL_SOCKET, libc::SO_BROADCAST, &on as *const _ as *const _, 4); } }
    watch(s);
    Ok(s)
}
// ---- the bell: one descriptor that tells when something has happened to any socket of the apps ----
#[cfg(target_os = "linux")]
mod way {
    /// Something that can be rung from any thread
    pub fn flag() -> i32 { unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) } }
    pub fn ring(f: i32) { let v = 1u64; unsafe { libc::write(f, &v as *const _ as *const _, 8); } }
    /// It was heard.
    pub fn calm(f: i32) { let mut v = 0u64; unsafe { libc::read(f, &mut v as *mut _ as *mut _, 8); } }
    /// The bell, and what `ring` needs for it
    pub fn hang() -> (i32, i32) { let b = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) }; let d = flag(); if d >= 0 { watch(b, d); } (b, d) }
    pub fn watch(bell: i32, s: i32) { let mut e = libc::epoll_event { events: (libc::EPOLLIN | libc::EPOLLOUT | libc::EPOLLRDHUP | libc::EPOLLET) as u32, u64: 0 }; unsafe { libc::epoll_ctl(bell, libc::EPOLL_CTL_ADD, s, &mut e); } }
    pub fn rang(bell: i32) -> bool {
        let mut e = [libc::epoll_event { events: 0, u64: 0 }; 64];
        let mut any = false;
        loop { let n = unsafe { libc::epoll_wait(bell, e.as_mut_ptr(), 64, 0) }; any |= n > 0; if n < 64 { return any; } }
    }
    pub fn poll(p: &mut [libc::pollfd], ns: u64) { let t = libc::timespec { tv_sec: (ns / 1_000_000_000) as _, tv_nsec: (ns % 1_000_000_000) as _ }; unsafe { libc::ppoll(p.as_mut_ptr(), p.len() as _, &t, std::ptr::null()); } }
}
/// The same with a kqueue: it tells about each change once (EV_CLEAR), and has an event of its own that anybody may cause.
#[cfg(target_os = "macos")]
mod way {
    fn event(id: usize, filter: i16, flags: u16, fflags: u32) -> libc::kevent { libc::kevent { ident: id, filter, flags, fflags, data: 0, udata: std::ptr::null_mut() } }
    fn tell(q: i32, l: &[libc::kevent]) { unsafe { libc::kevent(q, l.as_ptr(), l.len() as i32, std::ptr::null_mut(), 0, std::ptr::null()); } }
    pub fn flag() -> i32 { unsafe { let q = libc::kqueue(); if q >= 0 { libc::fcntl(q, libc::F_SETFD, libc::FD_CLOEXEC); tell(q, &[event(0, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0)]); } q } }
    pub fn ring(f: i32) { tell(f, &[event(0, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER)]); }
    pub fn calm(f: i32) { rang(f); }
    pub fn hang() -> (i32, i32) { let q = flag(); (q, q) }
    // (one after the other: what can't be written to may be read all the same)
    pub fn watch(bell: i32, s: i32) { for f in [libc::EVFILT_READ, libc::EVFILT_WRITE] { tell(bell, &[event(s as usize, f, libc::EV_ADD | libc::EV_CLEAR, 0)]); } }
    pub fn rang(bell: i32) -> bool {
        let (mut e, now) = ([event(0, 0, 0, 0); 64], libc::timespec { tv_sec: 0, tv_nsec: 0 });
        let mut any = false;
        loop { let n = unsafe { libc::kevent(bell, std::ptr::null(), 0, e.as_mut_ptr(), 64, &now) }; any |= n > 0; if n < 64 { return any; } }
    }
    /// `poll` counts in ms here. What is less than one is slept, so whoever rings meanwhile waits for less than that.
    pub fn poll(p: &mut [libc::pollfd], ns: u64) {
        let ms = (ns / 1_000_000).min(i32::MAX as u64) as i32;
        let n = unsafe { libc::poll(p.as_mut_ptr(), p.len() as _, ms) };
        if n == 0 && ms == 0 && ns > 0 { std::thread::sleep(std::time::Duration::from_nanos(ns)); unsafe { libc::poll(p.as_mut_ptr(), p.len() as _, 0); } }
    }
}
static BELL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static DOOR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
fn bell() -> i32 { BELL.load(std::sync::atomic::Ordering::Relaxed) }
fn hang() { let (b, d) = way::hang(); BELL.store(b, std::sync::atomic::Ordering::Relaxed); DOOR.store(d, std::sync::atomic::Ordering::Relaxed); }
pub fn watch(s: Sock) { door(); way::watch(bell(), s); }
/// Is there anything that could ring?
pub fn belled() -> bool { bell() >= 0 }
/// Has it rung since somebody asked last?
pub fn rang() -> bool { bell() >= 0 && way::rang(bell()) }
/// Now there is a bell, whether there are sockets or not.
pub fn door() { if bell() < 0 { hang(); } }
/// Ring it: something is there that nobody would notice otherwise. From any thread, once there is a door
pub fn stir() { ring(); }
/// From another thread
fn ring() { way::ring(DOOR.load(std::sync::atomic::Ordering::Relaxed)); }
/// Sleep so long, or until the bell rings.
pub fn rest(ns: u64) { if bell() < 0 && HANDS.load(std::sync::atomic::Ordering::Relaxed) < 0 { std::thread::sleep(std::time::Duration::from_nanos(ns)); } else { wait(&[], ns); } }
pub fn connect(s: Sock, to: Addr) -> Result<(), i32> { let a = addr(to); sys(unsafe { libc::connect(s, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) } as isize).map(|_| ()) }
/// Datagrams may come from anybody again.
pub fn part(s: Sock) -> Result<(), i32> { let mut a = addr(([0; 4], 0)); a.sin_family = libc::AF_UNSPEC as _; match sys(unsafe { libc::connect(s, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) } as isize) { /* a Mac does it and complains about the address (EAFNOSUPPORT) */ Err(97) if cfg!(target_os = "macos") => Ok(()), r => r.map(|_| ()) } }
pub fn send(s: Sock, b: &[u8]) -> Result<usize, i32> { sys(unsafe { libc::send(s, b.as_ptr() as *const _, b.len(), libc::MSG_NOSIGNAL) }) }
pub fn send_to(s: Sock, b: &[u8], to: Addr) -> Result<usize, i32> { let a = addr(to); sys(unsafe { libc::sendto(s, b.as_ptr() as *const _, b.len(), libc::MSG_NOSIGNAL, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) }) }
pub fn recv(s: Sock, b: &mut [u8], peek: bool) -> Result<(usize, Addr), i32> {
    let mut a = addr(([0; 4], 0));
    let mut l = std::mem::size_of_val(&a) as u32;
    let n = sys(unsafe { libc::recvfrom(s, b.as_mut_ptr() as *mut _, b.len(), if peek { libc::MSG_PEEK } else { 0 }, &mut a as *mut _ as *mut _, &mut l) })?;
    Ok((n, back(&a)))
}
/// What poll says about reading and writing
/// (0x2000 is POLLRDHUP: the other side has finished. macOS calls that POLLHUP, which means on Linux that both have: there nobody is at the other end any more)
pub fn ready(s: Sock) -> u16 {
    let mut p = libc::pollfd { fd: s, events: libc::POLLIN | libc::POLLOUT | if cfg!(target_os = "linux") { 0x2000 } else { 0 }, revents: 0 };
    unsafe { libc::poll(&mut p, 1, 0); }
    let r = p.revents as u16;
    if cfg!(target_os = "linux") || r & 0x10 == 0 { return r; }
    let (mut a, mut l) = (addr(([0; 4], 0)), 16u32);
    let one = unsafe { libc::getpeername(s, &mut a as *mut _ as *mut _, &mut l) } == 0;
    if one { r & !0x10 | 0x2001 } else { r | 0x2001 }
}
/// How much there is to read; of datagrams the first one
#[cfg(target_os = "linux")]
pub fn avail(s: Sock) -> usize { let mut n = 0i32; unsafe { libc::ioctl(s, libc::FIONREAD, &mut n); } n.max(0) as usize }
#[cfg(target_os = "macos")]
pub fn avail(s: Sock) -> usize { let (mut n, mut l) = (0i32, 4u32); unsafe { libc::getsockopt(s, libc::SOL_SOCKET, libc::SO_NREAD, &mut n as *mut _ as *mut _, &mut l); } n.max(0) as usize }
/// Does somebody want to connect?
pub fn knock(s: Sock) -> bool { ready(s) & 1 != 0 }
/// How a connection that was started ended: an error number, 0 if it is there, None while it is on its way.
pub fn connected(s: Sock) -> Option<i32> {
    let mut p = libc::pollfd { fd: s, events: libc::POLLOUT, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, 0) } <= 0 { return None; }
    let (mut e, mut l) = (0i32, 4u32);
    unsafe { libc::getsockopt(s, libc::SOL_SOCKET, libc::SO_ERROR, &mut e as *mut _ as *mut _, &mut l); }
    Some(super::errno(e))
}
pub fn name(s: Sock) -> Addr { let mut a = addr(([0; 4], 0)); let mut l = std::mem::size_of_val(&a) as u32; unsafe { libc::getsockname(s, &mut a as *mut _ as *mut _, &mut l); } back(&a) }
pub fn shut(s: Sock, how: i32) { unsafe { libc::shutdown(s, how); } }
pub fn close(s: Sock) { unsafe { libc::close(s); } }
/// This socket ends with this process. One that came from the process before would go on to the next one, and nobody there would know of it.
pub fn alone(s: Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC); } }
/// Look a name up without waiting: `done` gets the addresses on another thread.
pub fn lookup(h: &str, done: impl FnOnce(Vec<Vec<u8>>) + Send + 'static) { let (h, a) = (h.to_string(), crate::cold::blind()); std::thread::spawn(move || { let r = resolve(&h); drop(a); done(r); ring(); }); }
/// Hand out answers that have come in; here the other thread does that.
pub fn answers() {}
/// The servers that this computer asks for names
pub fn resolvers() -> Vec<[u8; 4]> {
    let s = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    s.lines().filter_map(|l| l.trim().strip_prefix("nameserver")).filter_map(|a| a.trim().parse::<std::net::Ipv4Addr>().ok()).map(|a| a.octets()).take(3).collect()
}
pub fn resolve(h: &str) -> Vec<Vec<u8>> { use std::net::ToSocketAddrs; (h, 0).to_socket_addrs().map_or(vec![], |i| i.filter_map(|a| if let std::net::IpAddr::V4(i) = a.ip() { Some(i.octets().to_vec()) } else { None }).collect()) }
/// The bell of the other hands (tinydroid_core::hands), if there are any: it has nothing to do with sockets
static HANDS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
pub fn crowd() {
    if HANDS.load(std::sync::atomic::Ordering::Relaxed) >= 0 { return; }
    HANDS.store(way::flag(), std::sync::atomic::Ordering::Relaxed);
    tinydroid_core::hands::bell(|| way::ring(HANDS.load(std::sync::atomic::Ordering::Relaxed)));
}
/// Sleep until there is something on one of these, the bell rings or `ns` are over; true: writing matters, too.
pub fn wait(l: &[(Sock, bool)], ns: u64) {
    let mut p: Vec<_> = l.iter().map(|(s, w)| libc::pollfd { fd: *s, events: libc::POLLIN | if *w { libc::POLLOUT } else { 0 }, revents: 0 }).collect();
    if bell() >= 0 { p.push(libc::pollfd { fd: bell(), events: libc::POLLIN, revents: 0 }); }
    let h = HANDS.load(std::sync::atomic::Ordering::Relaxed);
    if h >= 0 { p.push(libc::pollfd { fd: h, events: libc::POLLIN, revents: 0 }); }
    tinydroid_core::hands::sleep(|| {
        way::poll(&mut p, ns);
        if h >= 0 && p.last().is_some_and(|x| x.revents != 0) { way::calm(h); }
    });
}
/// A pipe that no other program gets to see: the end to read from, and the one to write to
pub fn pipe(p: &mut [i32; 2]) -> bool {
    #[cfg(target_os = "linux")]
    return unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) == 0 };
    #[cfg(target_os = "macos")]
    unsafe { if libc::pipe(p.as_mut_ptr()) != 0 { return false; } for f in p { alone(*f); } true }
}
