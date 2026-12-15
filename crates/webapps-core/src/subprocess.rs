// legacy: migrate to big_os_kit::subprocess::BigSubprocessSpec, which bounds the time and the
// output; webapps-core does not depend on big-os-kit yet.
use std::ffi::{OsStr, OsString};
use std::io;
use std::process::{Command, Output, Stdio};

#[derive(Debug, Clone)]
pub struct SubprocessSpec {
    program: OsString,
    args: Vec<OsString>,
    host: bool,
}

#[derive(Debug, Default)]
pub struct SubprocessSpecBuilder {
    program: Option<OsString>,
    args: Vec<OsString>,
    host: bool,
}

impl SubprocessSpec {
    pub fn builder() -> SubprocessSpecBuilder {
        SubprocessSpecBuilder::default()
    }

    /// Runs the command to completion and collects its output.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    pub fn run(&self) -> io::Result<Output> {
        self.command().output()
    }

    /// Starts the command with null standard streams and does not wait for it.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    pub fn spawn_detached(&self) -> io::Result<()> {
        self.command()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
    }

    fn command(&self) -> Command {
        let mut command = if self.host {
            crate::config::host_command(&self.program)
        } else {
            Command::new(&self.program)
        };
        command.args(&self.args);
        command
    }
}

impl SubprocessSpecBuilder {
    pub fn on_host(mut self) -> Self {
        self.host = true;
        self
    }

    pub fn program(mut self, program: impl AsRef<OsStr>) -> Self {
        self.program = Some(program.as_ref().to_os_string());
        self
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_os_string()));
        self
    }

    pub fn build(self) -> SubprocessSpec {
        SubprocessSpec {
            program: self.program.unwrap_or_default(),
            args: self.args,
            host: self.host,
        }
    }
}
