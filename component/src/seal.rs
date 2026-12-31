//! Seals this process off before it has read a byte of the component. After `all`, the kernel lets
//! it read its stdin, write its stdout and stderr, use a bounded amount of memory, tell the time,
//! wait and end. Anything else (a file, a socket, another program) ends it at once.

/// Address space, everything counted: the hard limit on memory. The engine's lists and texts have
/// limits of their own.
const MEMORY: u64 = 32 * 1024 * 1024;
/// Processor seconds over its whole life, for a loop no other limit reaches after namiOS is gone.
const PROCESSOR: u64 = 120;

#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7;

pub fn all() -> Result<(), String> {
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let limit = |what, most: u64| {
        let l = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: a plain call with a pointer to a local.
        unsafe { libc::setrlimit(what, &l) }
    };
    // SAFETY: plain calls; everything they need lives on this stack until they return.
    unsafe {
        libc::close_range(3, u32::MAX, 0);
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        if limit(libc::RLIMIT_AS, MEMORY) != 0 || limit(libc::RLIMIT_CPU, PROCESSOR) != 0 || limit(libc::RLIMIT_CORE, 0) != 0 || limit(libc::RLIMIT_NOFILE, 3) != 0 {
            return Err(failed("setrlimit"));
        }
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(failed("prctl"));
        }
        let mut filter = filter();
        let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };
        if libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program as *const _, 0, 0) != 0 {
            return Err(failed("seccomp"));
        }
    }
    Ok(())
}

/// Allowed whatever their arguments.
const FREE: &[libc::c_long] = &[
    libc::SYS_munmap, libc::SYS_mremap, libc::SYS_madvise, libc::SYS_brk, libc::SYS_futex, libc::SYS_clock_gettime, libc::SYS_gettimeofday, libc::SYS_exit, libc::SYS_exit_group,
    libc::SYS_rt_sigreturn, libc::SYS_rt_sigprocmask, libc::SYS_sigaltstack, libc::SYS_restart_syscall, libc::SYS_getrandom, libc::SYS_ppoll,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_poll,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_time,
];

fn filter() -> Vec<libc::sock_filter> {
    use libc::{BPF_ABS, BPF_JA, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_JSET, BPF_K, BPF_LD, BPF_RET, BPF_W, SECCOMP_RET_ALLOW, SECCOMP_RET_KILL_PROCESS};
    let _ = BPF_JA;
    let op = |code: u32, jt, jf, k| libc::sock_filter { code: code as u16, jt, jf, k };
    let load = |at| op(BPF_LD | BPF_W | BPF_ABS, 0, 0, at);
    let is = |k: u32, jt, jf| op(BPF_JMP | BPF_JEQ | BPF_K, jt, jf, k);
    let any_bit = |k: u32, jt, jf| op(BPF_JMP | BPF_JSET | BPF_K, jt, jf, k);
    let (kill, allow) = (op(BPF_RET | BPF_K, 0, 0, SECCOMP_RET_KILL_PROCESS), op(BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW));
    // seccomp_data: the call's number at 0, the architecture at 4, the arguments from 16, 8 bytes each.
    let arg = |n: u32| 16 + 8 * n;
    let mut f = vec![load(4), is(ARCH, 1, 0), kill, load(0), op(BPF_JMP | BPF_JGE | BPF_K, 0, 1, 0x4000_0000), kill];
    for call in FREE {
        f.extend([is(*call as u32, 0, 1), allow]);
    }
    // read: from stdin. write: to stdout and stderr.
    f.extend([is(libc::SYS_read as u32, 0, 4), load(arg(0)), is(0, 0, 1), allow, kill]);
    f.extend([is(libc::SYS_write as u32, 0, 5), load(arg(0)), is(1, 1, 0), is(2, 0, 1), allow, kill]);
    // Memory, never to run code from.
    for call in [libc::SYS_mmap, libc::SYS_mprotect] {
        f.extend([is(call as u32, 0, 4), load(arg(2)), any_bit(libc::PROT_EXEC as u32, 1, 0), allow, kill]);
    }
    f.push(kill);
    f
}

#[cfg(test)]
mod tests {
    /// How a child of ours ends that seals itself off and then does `what`.
    fn ends(what: fn() -> bool) -> i32 {
        // SAFETY: the child makes plain calls and leaves by _exit.
        unsafe {
            match libc::fork() {
                0 => {
                    let ok = super::all().is_ok() && what();
                    libc::syscall(libc::SYS_exit_group, if ok { 0 } else { 7 });
                    unreachable!()
                }
                child => {
                    let mut status = 0;
                    libc::waitpid(child, &mut status, 0);
                    if libc::WIFSIGNALED(status) { -libc::WTERMSIG(status) } else { libc::WEXITSTATUS(status) }
                }
            }
        }
    }

    #[test]
    fn what_is_left_and_what_ends_it() {
        // SAFETY: plain system calls, in a child each.
        unsafe {
            assert_eq!(ends(|| true), 0);
            let sys = -libc::SIGSYS;
            assert_eq!(ends(|| libc::open(c"/etc/passwd".as_ptr(), 0) < 0), sys, "a file");
            assert_eq!(ends(|| libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) < 0), sys, "a socket");
            assert_eq!(ends(|| libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) < 0), sys, "a local socket");
            assert_eq!(ends(|| libc::fork() < 0), sys, "a process");
            assert_eq!(ends(|| libc::execve(c"/bin/sh".as_ptr(), std::ptr::null(), std::ptr::null()) < 0), sys, "a program");
            assert_eq!(ends(|| libc::kill(libc::getppid(), 0) == 0), sys, "a signal");
            assert_eq!(ends(|| libc::write(5, std::ptr::null(), 0) == 0), sys, "another descriptor");
            assert_eq!(ends(|| libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) != libc::MAP_FAILED), sys, "memory to run");
            assert_eq!(ends(|| libc::mmap(std::ptr::null_mut(), 40 << 20, libc::PROT_READ, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) == libc::MAP_FAILED), 0, "more memory than its limit");
        }
    }
}
