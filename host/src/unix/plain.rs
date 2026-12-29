//! Pages of memory where they are not packed: on macOS, and on Linux where the processor is not an x86-64. cold.rs finds out from `prepare` that there is nothing for it to do, so most of
//! this is never called. What is left are threads, memory outside of the program's heap, and faults in the code of an app.
use std::ffi::c_void;
use std::sync::atomic::*;

pub fn me() -> i32 {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    std::thread_local! { static ME: i32 = NEXT.fetch_add(1, Ordering::Relaxed); }
    ME.with(|m| *m)
}
pub fn die(s: &str) -> ! { unsafe { libc::write(2, s.as_ptr() as *const c_void, s.len()); libc::abort() } }
/// Is there anything here that cold.rs could work with? No. (Whoever wants to pack needs a way into pages that are locked, which only Linux on x86-64 and Windows have so far.)
pub fn prepare() -> Option<usize> { None }
pub fn grab(n: usize) -> usize { own(n) as usize }
pub fn reserve(n: usize) -> usize { grab(n) }
pub fn commit(_a: usize, _n: usize) -> bool { true }
pub fn protect(_a: usize, _n: usize, _p: i32) -> bool { false }
pub fn there(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
pub fn written(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
pub fn guest() -> (usize, usize) { (0, 0) }
pub fn cage() -> (usize, usize) { (0, 0) }
pub fn ghosts() -> (usize, usize) { (0, 0) }
pub fn bloks() -> (usize, usize) { (0, 0) }
pub fn drop(_a: usize, _n: usize) {}
pub fn blank(_a: usize, _n: usize) {}
/// Memory of the heap becomes zeros. (big.rs asks for it, where that is in use)
pub fn zero(a: usize, n: usize) -> bool { unsafe { std::ptr::write_bytes(a as *mut u8, 0, n); } true }
#[inline(always)]
pub fn ask(_a: usize, _n: usize) -> bool { true }
pub fn renew_all(_a: usize, _n: usize) -> bool { false }
pub fn peek(_a: usize, _b: *mut u8) -> bool { false }
pub fn copy(_a: usize, _b: *mut u8) -> bool { false }
pub fn show(_a: usize) {}
pub fn hide(_a: usize) {}
pub fn bring(_a: usize, _b: *const u8, _p: i32, _alone: bool) -> bool { false }
pub fn fill(_a: usize, _b: *const u8, _n: usize, _alone: bool) -> bool { false }
pub fn renew(_a: usize, _p: i32) -> bool { false }
pub const LAZY: bool = false;
pub fn missing(_a: usize, _n: usize) -> bool { false }
pub fn heap_end() -> usize { 0 }
/// Memory without contents (ghost.rs in the core) and blocks in a place of their own (a64/blok.rs) are there for the packer: without them the allocator of the system gives what an app wants.
pub fn space() {}

/// This program ends when we do. (Here it finds out by itself)
pub fn ours(_: &std::process::Child) {}
/// `f(x)` on a thread of its own that is not known to anybody else
pub fn lone<T: Send + 'static>(f: fn(T), x: T) -> bool { std::thread::Builder::new().stack_size(128 << 10).spawn(move || f(x)).is_ok() }
/// `n` bytes, zeros, that are not in the program's heap; null: there are none
pub fn own(n: usize) -> *mut u8 { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) }; if p == libc::MAP_FAILED { std::ptr::null_mut() } else { p as *mut u8 } }
pub fn give(p: *mut u8, n: usize) { unsafe { libc::munmap(p as *mut _, n); } }
/// Somebody who does `f` for ever
pub fn thread(f: fn()) -> bool { lone(|f: fn()| f(), f) }

// ---- faults ----
/// Who was asked before: for memory that is not there, and for memory that may not be used like that. (Which of the two it is depends on the system)
static mut OLD: [std::mem::MaybeUninit<libc::sigaction>; 2] = [const { std::mem::MaybeUninit::uninit() }; 2];
const SIGNALS: [i32; 2] = [libc::SIGSEGV, libc::SIGBUS];
/// Hear about faults from now on.
pub fn catch() {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) { return; }
    for (k, s) in SIGNALS.iter().enumerate() {
        unsafe {
            let mut a: libc::sigaction = std::mem::zeroed();
            a.sa_sigaction = fault as *const () as usize;
            // (it does not come back from here when it goes on elsewhere, and the next one has to be heard, too)
            a.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER;
            #[allow(static_mut_refs)]
            libc::sigaction(*s, &a, OLD[k].as_mut_ptr());
        }
    }
}
extern "C" fn fault(s: i32, i: *mut libc::siginfo_t, ctx: *mut c_void) {
    unsafe {
        // code of an app that touched what is not there
        if resume(ctx, (*i).si_addr() as u64) { return; }
        // not ours: whoever was asked before gets the next try
        let k = SIGNALS.iter().position(|x| *x == s).unwrap_or(0);
        #[allow(static_mut_refs)]
        libc::sigaction(s, OLD[k].as_ptr(), std::ptr::null_mut());
    }
}
/// True if execution goes on where somebody waits for it.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
unsafe fn resume(ctx: *mut c_void, a: u64) -> bool {
    let m = &mut (*(ctx as *mut libc::ucontext_t)).uc_mcontext;
    let mut r = tinydroid_core::a64::trap::Regs { x0: m.regs[0], sp: m.sp, pc: m.pc };
    if !tinydroid_core::a64::trap::fault(&mut r, a) { return false; }
    (m.regs[0], m.sp, m.pc) = (r.x0, r.sp, r.pc);
    true
}
/// The registers are behind a pointer at 48 (<sys/_types/_ucontext.h>). There come first 16 bytes about the fault, then x0 to x28, fp, lr, sp and pc (<mach/arm/_structs.h>).
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
unsafe fn resume(ctx: *mut c_void, a: u64) -> bool {
    let x = (*((ctx as usize + 48) as *const usize) + 16) as *mut u64;
    let mut r = tinydroid_core::a64::trap::Regs { x0: *x, sp: *x.add(31), pc: *x.add(32) };
    if !tinydroid_core::a64::trap::fault(&mut r, a) { return false; }
    (*x, *x.add(31), *x.add(32)) = (r.x0, r.sp, r.pc);
    true
}
/// The same on an Intel processor: rax, rbx, rcx, rdx, rdi, rsi, rbp, rsp, r8 to r15, rip, rflags (<mach/i386/_structs.h>)
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
unsafe fn resume(ctx: *mut c_void, a: u64) -> bool {
    const GP: [usize; 16] = [0, 2, 3, 1, 7, 6, 5, 4, 8, 9, 10, 11, 12, 13, 14, 15];
    let g = (*((ctx as usize + 48) as *const usize) + 16) as *mut u64;
    // (only translated code looks at those for numbers, and there is none here)
    let mut r = tinydroid_core::a64::trap::Regs { gp: GP.map(|k| *g.add(k)), ip: *g.add(16), flags: *g.add(17), xmm: std::ptr::null() };
    if !tinydroid_core::a64::trap::fault(&mut r, a) { return false; }
    for (k, v) in GP.iter().zip(r.gp) { *g.add(*k) = v; }
    (*g.add(16), *g.add(17)) = (r.ip, r.flags);
    true
}

/// Only one thread runs code of an app here, and the guard counts on that; tests run side by side.
#[cfg(test)]
pub fn turn() -> std::sync::MutexGuard<'static, ()> { static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(()); TURN.lock().unwrap_or_else(|e| e.into_inner()) }
#[cfg(test)]
mod tests {
    use tinydroid_core::a64::trap;
    /// Code that touches what is not there stops, and everything around it goes on: with its registers, again and again, and one guard inside of another.
    #[test]
    fn faults() {
        let _turn = super::turn();
        super::catch();
        let none = super::super::grain() as u64 / 2;
        let keep = std::hint::black_box([1.5f64, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5]);
        let mut sum = 0.;
        for k in 0..2000u64 {
            let r = trap::catch(|| { let inner = trap::catch(|| unsafe { ((none + k % 64 * 8) as usize as *const u64).read_volatile() }); assert!(inner.is_none() && trap::address() == none + k % 64 * 8); k });
            assert_eq!(r, Some(k));
            sum += keep.iter().map(|x| x * k as f64).sum::<f64>();
        }
        assert_eq!(sum, 40. * (0..2000).sum::<u64>() as f64);
        assert!(trap::catch(|| unsafe { (none as usize as *mut u8).write_volatile(1) }).is_none());
        // memory that may only be read
        let p = super::own(super::super::grain());
        assert_eq!(unsafe { libc::mprotect(p as *mut _, super::super::grain(), 1) }, 0);
        assert!(trap::catch(|| unsafe { p.write_volatile(1) }).is_none() && trap::address() == p as u64);
        assert_eq!(trap::catch(|| unsafe { p.read_volatile() }), Some(0));
        assert_eq!((trap::word(p as u64), trap::word(none & !3)), (Some(0), None));
    }
}
