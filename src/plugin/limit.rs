//! A time limit for Lua code, so that an endless loop in a plugin can't hang sb.

use std::cell::RefCell;
use std::ffi::c_int;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mlua::{Lua, ffi};

/// Computing time one call into a plugin may use.
pub(crate) const CPU_LIMIT: Duration = Duration::from_secs(5);

/// How many Lua instructions run between two looks at the clock.
const CHECK_EVERY: c_int = 10_000;

struct Limit {
    /// As [`thread_cpu_time`].
    deadline: Duration,
    allowed: Duration,
    cancel: Option<Arc<AtomicBool>>,
}

thread_local! {
    /// Applies to the Lua code running on this thread.
    static LIMIT: RefCell<Option<Limit>> = const { RefCell::new(None) };
}

/// Run `f`, which calls into `lua`, making the Lua code fail once it has used
/// `limit` of computing time or `cancel` is set.
///
/// Waiting doesn't count: for the user's answer to a prompt, or for a command
/// like `git push`.
pub(crate) fn limited<T>(
    lua: &Lua,
    limit: Duration,
    cancel: Option<Arc<AtomicBool>>,
    f: impl FnOnce() -> T,
) -> T {
    /// Puts back the limit of an outer call, also after a panic.
    struct Restore(Option<Limit>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMIT.set(self.0.take());
        }
    }
    let _restore = Restore(LIMIT.replace(Some(Limit {
        deadline: thread_cpu_time() + limit,
        allowed: limit,
        cancel,
    })));
    // Not `Lua::set_hook`, which ignores coroutines. They inherit Lua's own
    // hooks when created. The hook stays, doing nothing while there is no limit.
    // SAFETY: only sets the hook; the stack is left alone.
    let hooked = unsafe { lua.exec_raw::<()>((), |state| set_hook(state, CHECK_EVERY)) };
    debug_assert!(hooked.is_ok());
    f()
}

unsafe fn set_hook(state: *mut ffi::lua_State, every: c_int) {
    unsafe { ffi::lua_sethook(state, Some(check_limit), ffi::LUA_MASKCOUNT, every) };
}

/// Called by Lua every so many instructions of each coroutine.
unsafe extern "C-unwind" fn check_limit(state: *mut ffi::lua_State, _: *mut ffi::lua_Debug) {
    enum Verdict {
        Continue,
        Cancelled,
        TooLong(c_int),
    }
    let verdict = LIMIT.with_borrow(|limit| match limit {
        Some(l) if l.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) => {
            Verdict::Cancelled
        }
        Some(l) if thread_cpu_time() > l.deadline => Verdict::TooLong(l.allowed.as_secs() as c_int),
        _ => Verdict::Continue,
    });
    // SAFETY: `state` is the running coroutine. Raising an error leaves this
    // function without running destructors; no value here needs one.
    unsafe {
        match verdict {
            Verdict::Continue => {
                if ffi::lua_gethookcount(state) != CHECK_EVERY {
                    set_hook(state, CHECK_EVERY);
                }
            }
            // From now on at every instruction: code that catches the error
            // with `pcall` in a loop must not go on.
            Verdict::Cancelled => {
                set_hook(state, 1);
                ffi::luaL_error(state, c"cancelled".as_ptr());
            }
            Verdict::TooLong(secs) => {
                set_hook(state, 1);
                ffi::luaL_error(state, c"stopped: still computing after %d s".as_ptr(), secs);
            }
        }
    }
}

/// Computing time this thread has used so far.
fn thread_cpu_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: &str, limit_ms: u64, cancel: bool) -> Result<(), String> {
        let lua = Lua::new();
        let limit = Duration::from_millis(limit_ms);
        let cancel = Some(Arc::new(AtomicBool::new(cancel)));
        limited(&lua, limit, cancel, || lua.load(code).exec()).map_err(|e| e.to_string())
    }

    #[test]
    fn endless_loops_are_stopped() {
        let error = run("while true do end", 50, false).unwrap_err();
        assert!(error.contains("still computing"), "{error}");
        let error = run("while true do end", 60_000, true).unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
    }

    #[test]
    fn coroutines_and_caught_errors_are_no_way_around() {
        for code in [
            "coroutine.wrap(function() while true do end end)()",
            "while true do coroutine.resume(coroutine.create(function() while true do end end)) end",
            "while true do pcall(function() while true do end end) end",
            "coroutine.wrap(function() while true do pcall(function() while true do end end) end end)()",
        ] {
            let error = run(code, 50, false).unwrap_err();
            assert!(error.contains("still computing"), "{code}: {error}");
        }
    }

    #[test]
    fn a_coroutine_is_held_to_the_limit_of_each_call() {
        let lua = Lua::new();
        let call = |code: &str| {
            let run = || lua.load(code).exec();
            limited(&lua, Duration::from_millis(100), None, run)
        };
        let count = "for i = 1, 100000 do end";
        call(&format!(
            "co = coroutine.create(function() while not stuck do {count} coroutine.yield() end \
             while true do end end)"
        ))
        .unwrap();
        // Together these take longer than one may.
        let start = thread_cpu_time();
        while thread_cpu_time() - start < Duration::from_millis(250) {
            call("assert(coroutine.resume(co))").unwrap();
        }
        let error = call("stuck = true assert(coroutine.resume(co))").unwrap_err();
        assert!(error.to_string().contains("still computing"), "{error}");
        call(count).unwrap();
    }

    #[test]
    fn waiting_does_not_count() {
        // Not os.execute: it changes how the whole process treats SIGINT for a
        // moment, which another test relies on.
        let code = "io.popen('sleep 0.4'):read('a') \
                    local n = 0 for i = 1, 50000 do n = n + i end";
        run(code, 200, false).unwrap();
    }
}
