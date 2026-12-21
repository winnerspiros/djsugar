//! The app's last step on a phone: the process ends at once.

/// Ends the process now, skipping what libraries registered for exit: the audio and binder libraries' destructors
/// destroy mutexes their still running threads then take, and a phone aborted on every quit. Nothing of the app's is
/// lost: the log is written to its file line by line.
#[allow(unsafe_code, reason = "a libc call")]
pub(crate) fn now(code: i32) -> ! {
    // SAFETY: _exit only ends the process.
    unsafe { libc::_exit(code) }
}

#[cfg(test)]
mod tests {
    /// Set in the child process the test starts, which ends itself as the app does.
    const CHILD: &str = "DJSUGAR_END_CHILD";

    #[allow(unsafe_code, reason = "registers a handler to run at exit, as the system's libraries do")]
    #[test]
    fn ending_skips_what_libraries_registered_to_run_at_exit() {
        extern "C" fn at_exit() {
            // SAFETY: ends the process with a code the test looks for.
            unsafe { libc::_exit(3) }
        }
        if std::env::var_os(CHILD).is_some() {
            // SAFETY: the handler is a plain function, alive as long as the process.
            unsafe { libc::atexit(at_exit) };
            super::now(0);
        }
        let name = format!("{}::ending_skips_what_libraries_registered_to_run_at_exit", module_path!());
        let name = name.split_once("::").map_or(name.as_str(), |(_, rest)| rest);
        let me = std::env::current_exe().expect("the test's own program");
        let status = std::process::Command::new(me)
            .args(["--exact", name, "--test-threads=1"])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::null())
            .status()
            .expect("the child runs");
        assert_eq!(status.code(), Some(0), "what was registered to run at exit ran");
    }
}
