//! Başka program çalıştırma (rust2rattle üretti). Rust'ta std'nin kendisi. Rattle program başlatamaz: orada komut düz
//! veridir (ad, seçenekler, klasör, ortam), çalıştırma anı dışarıdan bağlanan göstericiye (`KAPI_KOMUT`) verilir.
#![allow(unused_imports, dead_code)]

#[cfg(not(feature = "rattle"))]
pub(crate) use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};

#[cfg(feature = "rattle")]
pub(crate) use model::{Child, ChildStdin, Command, ExitStatus, KAPI_KOMUT, Output, Step, Stdio};

#[cfg(feature = "rattle")]
mod model {
    use std::cell::RefCell;
    use std::ffi::{OsStr, OsString};
    use std::fmt;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::OnceLock;

    /// Çalıştırmanın adımı: `Output` ve `Status` bekler; `Spawn` yalnız başlatır, `Wait` verilen girdiyle bitirir.
    pub(crate) enum Step<'a> {
        Output,
        Status,
        Spawn,
        Wait(&'a [u8]),
    }

    pub(crate) static KAPI_KOMUT: OnceLock<fn(&Command, Step<'_>) -> io::Result<Output>> = OnceLock::new();

    fn run(c: &Command, step: Step<'_>) -> io::Result<Output> {
        match KAPI_KOMUT.get() {
            Some(f) => f(c, step),
            None => panic!("kapı bağlı değil: komut"),
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Stdio {
        Inherit,
        Null,
        Piped,
    }

    impl Stdio {
        pub(crate) fn inherit() -> Stdio {
            Stdio::Inherit
        }
        pub(crate) fn null() -> Stdio {
            Stdio::Null
        }
        pub(crate) fn piped() -> Stdio {
            Stdio::Piped
        }
    }

    #[derive(Clone, Debug)]
    pub(crate) struct Command {
        pub(crate) program: OsString,
        pub(crate) args: Vec<OsString>,
        /// `None`: bu değişken silinir.
        pub(crate) envs: Vec<(OsString, Option<OsString>)>,
        pub(crate) env_cleared: bool,
        pub(crate) dir: Option<PathBuf>,
        pub(crate) stdin: Option<Stdio>,
        pub(crate) stdout: Option<Stdio>,
        pub(crate) stderr: Option<Stdio>,
    }

    impl Command {
        pub(crate) fn new<S: AsRef<OsStr>>(program: S) -> Command {
            Command {
                program: program.as_ref().to_os_string(),
                args: Vec::new(),
                envs: Vec::new(),
                env_cleared: false,
                dir: None,
                stdin: None,
                stdout: None,
                stderr: None,
            }
        }
        pub(crate) fn arg<S: AsRef<OsStr>>(&mut self, arg: S) -> &mut Command {
            self.args.push(arg.as_ref().to_os_string());
            self
        }
        pub(crate) fn args<I, S>(&mut self, args: I) -> &mut Command
        where
            I: IntoIterator<Item = S>,
            S: AsRef<OsStr>,
        {
            for a in args {
                self.args.push(a.as_ref().to_os_string());
            }
            self
        }
        pub(crate) fn env<K: AsRef<OsStr>, V: AsRef<OsStr>>(&mut self, key: K, value: V) -> &mut Command {
            self.envs.push((key.as_ref().to_os_string(), Some(value.as_ref().to_os_string())));
            self
        }
        pub(crate) fn env_remove<K: AsRef<OsStr>>(&mut self, key: K) -> &mut Command {
            self.envs.push((key.as_ref().to_os_string(), None));
            self
        }
        pub(crate) fn env_clear(&mut self) -> &mut Command {
            self.envs.clear();
            self.env_cleared = true;
            self
        }
        pub(crate) fn current_dir<P: AsRef<Path>>(&mut self, dir: P) -> &mut Command {
            self.dir = Some(dir.as_ref().to_path_buf());
            self
        }
        pub(crate) fn stdin(&mut self, to: Stdio) -> &mut Command {
            self.stdin = Some(to);
            self
        }
        pub(crate) fn stdout(&mut self, to: Stdio) -> &mut Command {
            self.stdout = Some(to);
            self
        }
        pub(crate) fn stderr(&mut self, to: Stdio) -> &mut Command {
            self.stderr = Some(to);
            self
        }
        pub(crate) fn get_program(&self) -> &OsStr {
            &self.program
        }
        pub(crate) fn output(&mut self) -> io::Result<Output> {
            run(self, Step::Output)
        }
        pub(crate) fn status(&mut self) -> io::Result<ExitStatus> {
            match run(self, Step::Status) {
                Ok(o) => Ok(o.status),
                Err(e) => Err(e),
            }
        }
        pub(crate) fn spawn(&mut self) -> io::Result<Child> {
            match run(self, Step::Spawn) {
                Ok(_) => {}
                Err(e) => return Err(e),
            }
            let sent = Rc::new(RefCell::new(Vec::new()));
            let stdin = match self.stdin {
                Some(Stdio::Piped) => Some(ChildStdin { sent: sent.clone() }),
                _ => None,
            };
            Ok(Child { command: self.clone(), sent, stdin })
        }
    }

    pub(crate) struct ChildStdin {
        sent: Rc<RefCell<Vec<u8>>>,
    }

    impl io::Write for ChildStdin {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.sent.borrow_mut().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub(crate) struct Child {
        command: Command,
        sent: Rc<RefCell<Vec<u8>>>,
        pub(crate) stdin: Option<ChildStdin>,
    }

    impl Child {
        pub(crate) fn wait_with_output(self) -> io::Result<Output> {
            let sent = self.sent.borrow().clone();
            run(&self.command, Step::Wait(&sent))
        }
        pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
            let sent = self.sent.borrow().clone();
            match run(&self.command, Step::Wait(&sent)) {
                Ok(o) => Ok(o.status),
                Err(e) => Err(e),
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct ExitStatus {
        /// `None`: bir sinyalle durdu.
        pub(crate) code: Option<i32>,
    }

    impl ExitStatus {
        pub(crate) fn success(&self) -> bool {
            self.code == Some(0)
        }
        pub(crate) fn code(&self) -> Option<i32> {
            self.code
        }
    }

    impl fmt::Display for ExitStatus {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.code {
                Some(c) => write!(f, "exit status: {c}"),
                None => f.write_str("signal"),
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Output {
        pub(crate) status: ExitStatus,
        pub(crate) stdout: Vec<u8>,
        pub(crate) stderr: Vec<u8>,
    }
}
