//! How every test starts a program: with none of the caller's environment but
//! [`PASSED`]. A variable exported around `cargo test` (a git hook's GIT_DIR,
//! GIT_CONFIG_PARAMETERS, FIVEW_TRUNK) reaches no child. What the harness
//! itself reads (FIVEW_TEST_BIN, FIVEW_BENCH_*) it reads from its own.

/// A command's type; [`Command::new`] makes one.
pub type Cmd = std::process::Command;

const PASSED: [&str; 3] = [
    // To find git, sh, gpg, curl and the rest.
    "PATH",
    // Where the caller, a sandbox or a jail may put the only writable temp dir.
    "TMPDIR",
    // Coverage builds: without it, a binary writes its profile into its cwd,
    // which here is a scratch checkout that must stay clean.
    "LLVM_PROFILE_FILE",
];

/// Drop every variable, set or inherited, but [`PASSED`]: call it before
/// setting any.
pub fn clean(c: &mut Cmd) {
    c.env_clear();
    for k in PASSED {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
}

/// Stands where `std`'s `Command` would, so that a test's `Command::new` cannot
/// leave the environment in.
pub struct Command;

impl Command {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(program: impl AsRef<std::ffi::OsStr>) -> Cmd {
        let mut c = Cmd::new(program);
        clean(&mut c);
        c
    }
}
