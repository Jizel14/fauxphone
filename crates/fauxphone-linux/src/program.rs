//! One program running in a space: the app, a service or the screen.

use crate::clock::stamp;
use crate::space::children;
use fauxphone_core::driver::Result;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// A line written by a program, with the real instant when it was read.
pub struct Line {
    pub stamp: i64,
    pub source: String,
    pub text: String,
}

/// `child` is `nsenter`; the program itself is its child, in another process namespace.
pub struct Program {
    child: Child,
    ended: Option<ExitStatus>,
}

impl Program {
    pub fn start(mut command: Command, source: &str, lines: &Sender<Line>) -> Result<Program> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let pipes: [Option<Box<dyn Read + Send>>; 2] = [
            child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
            child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        ];
        for pipe in pipes.into_iter().flatten() {
            let (lines, source) = (lines.clone(), source.to_string());
            std::thread::spawn(move || {
                // Bytes, not `lines()`: a program may write something that is not UTF-8. A line longer than 64 KiB is cut.
                let mut reader = BufReader::new(pipe);
                let mut bytes = vec![];
                while matches!((&mut reader).take(65536).read_until(b'\n', &mut bytes), Ok(1..)) {
                    let text = String::from_utf8_lossy(&bytes).trim_end().to_string();
                    bytes.clear();
                    if lines.send(Line { stamp: stamp(), source: source.clone(), text }).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(Program { child, ended: None })
    }

    pub fn send(&mut self, line: &str) -> Result<()> {
        if let Some(input) = &mut self.child.stdin {
            input.write_all(format!("{line}\n").as_bytes())?;
            input.flush()?;
        }
        Ok(())
    }

    /// How it ended, or `None` while it runs.
    pub fn ended(&mut self) -> Option<ExitStatus> {
        if self.ended.is_none() {
            self.ended = self.child.try_wait().ok().flatten();
        }
        self.ended
    }

    /// Signals the program and everything it started, never `nsenter` itself: it reports how the program ended.
    fn signal(&self, signal: i32) {
        let mut todo = children(self.child.id());
        while let Some(pid) = todo.pop() {
            todo.extend(children(pid));
            // SAFETY: a plain system call. The number was just read as a descendant of our own child.
            unsafe { libc::kill(pid as i32, signal) };
        }
    }

    pub fn stop(&mut self, patience: Duration) {
        self.end_with(libc::SIGTERM, patience);
        self.kill();
    }

    pub fn kill(&mut self) {
        self.end_with(libc::SIGKILL, Duration::from_secs(2));
        if self.ended().is_none() {
            // The program had not even started inside `nsenter`.
            let _ = self.child.kill();
            self.ended = self.child.wait().ok();
        }
    }

    fn end_with(&mut self, signal: i32, patience: Duration) {
        let limit = Instant::now() + patience;
        while self.ended().is_none() && Instant::now() < limit {
            self.signal(signal);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}
