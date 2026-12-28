//! A time limit for Lua code, so that an endless loop in a plugin can't hang sb.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mlua::{HookTriggers, Lua, VmState};

/// Computing time one call into a plugin may use.
pub(crate) const CPU_LIMIT: Duration = Duration::from_secs(5);

/// How many Lua instructions run between two looks at the clock.
const CHECK_EVERY: u32 = 10_000;

/// Run `f`, which calls into `lua`, making the Lua code fail once it has used
/// `limit` of computing time or `cancel` is set.
///
/// Waiting doesn't count: for the user's answer to a prompt, or for a command
/// like `git push`. Not covered is code in coroutines, which mlua's hook does
/// not follow.
pub(crate) fn limited<T>(
    lua: &Lua,
    limit: Duration,
    cancel: Option<Arc<AtomicBool>>,
    f: impl FnOnce() -> T,
) -> T {
    let deadline = thread_cpu_time() + limit;
    let triggers = HookTriggers::new().every_nth_instruction(CHECK_EVERY);
    lua.set_hook(triggers, move |_, _| {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(mlua::Error::runtime("cancelled"));
        }
        if thread_cpu_time() > deadline {
            return Err(mlua::Error::runtime(format!(
                "stopped: still computing after {} s",
                limit.as_secs()
            )));
        }
        Ok(VmState::Continue)
    });
    let result = f();
    lua.remove_hook();
    result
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
    fn waiting_does_not_count() {
        // Not os.execute: it changes how the whole process treats SIGINT for a
        // moment, which another test relies on.
        let code = "io.popen('sleep 0.4'):read('a') \
                    local n = 0 for i = 1, 50000 do n = n + i end";
        run(code, 200, false).unwrap();
    }
}
