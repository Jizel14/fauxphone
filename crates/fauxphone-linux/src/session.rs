use crate::clock::Clock;
use crate::program::{Line, Program};
use crate::space::{Side, Space};
use fauxphone_core::driver::*;
use fauxphone_model::{
    Action, AppSpec, Capability, Event, InputMode, Key, Network, ServiceSpec, Target, Time, WorldSpec,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// A line that starts with this is an event; the rest is a JSON object with the field `event`.
const PREFIX: &str = "@fauxphone ";
const APP: &str = "app";
const DISPLAY: &str = ":0";
/// Real time between two looks at the memory of the world.
const LOOK: Duration = Duration::from_millis(500);

// The order of the fields is the order of the end: programs first, then the space, then the clock.
pub struct LinuxSession {
    app: Option<Program>,
    services: HashMap<String, Program>,
    screen: Option<Program>,
    space: Space,
    clock: Clock,
    spec: WorldSpec,
    lines: Receiver<Line>,
    lines_in: Sender<Line>,
    waiting: Vec<Event>,
    /// Elements that the app reported, with their bounds.
    ui: BTreeMap<String, UiNode>,
    /// The window of this launch was seen on the screen.
    window_shown: bool,
    attached_before_launch: i64,
    network: Network,
    last_look: Instant,
}

impl LinuxSession {
    pub fn open(spec: &WorldSpec) -> Result<Self> {
        for d in ["home", "tmp", "run"] {
            std::fs::create_dir_all(spec.dir.join(d))?;
        }
        let clock = Clock::create(&spec.dir, spec.speed, spec.start_wall_s)?;
        let names: Vec<&str> = spec.services.iter().map(|s| s.name.as_str()).collect();
        let space = Space::create(&spec.dir, &names, spec.memory_mb)?;
        let (lines_in, lines) = channel();
        let mut s = LinuxSession {
            app: None,
            services: HashMap::new(),
            screen: None,
            space,
            clock,
            spec: spec.clone(),
            lines,
            lines_in,
            waiting: vec![],
            ui: BTreeMap::new(),
            window_shown: false,
            attached_before_launch: 0,
            network: Network::Online,
            last_look: Instant::now(),
        };
        if spec.app.input == InputMode::Native {
            s.start_screen()?;
        }
        for service in &spec.services {
            s.start_service(service)?;
        }
        s.clock.start();
        Ok(s)
    }

    /// A clean environment: nothing of the user's session, so that a run does not depend on it.
    fn command(&self, side: Side, command: &[String], env: &BTreeMap<String, String>) -> Result<Command> {
        let [program, args @ ..] = command else {
            return Err(DriverError::Refused("the command to run is empty".into()));
        };
        let dir = |name: &str| self.spec.dir.join(name);
        let mut c = self.space.command(side, "env");
        // Given to `env`, not to `nsenter`: the clock is for the program only.
        c.arg(format!("LD_PRELOAD={}", self.clock.library.display()));
        c.arg(format!("FAUXPHONE_CLOCK={}", self.clock.page_path.display()));
        c.arg(program).args(args);
        c.env_clear();
        for name in ["PATH", "LD_LIBRARY_PATH"] {
            if let Some(v) = std::env::var_os(name) {
                c.env(name, v);
            }
        }
        c.envs([("LANG", "C.UTF-8"), ("TZ", "UTC"), ("DISPLAY", DISPLAY), ("GDK_BACKEND", "x11")]);
        // No accessibility bus and no graphics card: neither exists in the world.
        c.envs([("NO_AT_BRIDGE", "1"), ("LIBGL_ALWAYS_SOFTWARE", "1")]);
        let folders: [(&str, PathBuf); 3] =
            [("HOME", dir("home")), ("TMPDIR", dir("tmp")), ("XDG_RUNTIME_DIR", dir("run"))];
        c.envs(folders);
        c.envs(env);
        Ok(c)
    }

    fn start_screen(&mut self) -> Result<()> {
        let mut c = self.space.command(Side::Device, "Xvfb");
        c.args([DISPLAY, "-screen", "0", "1280x720x24", "-nolisten", "tcp", "-nolock", "-noreset"]);
        // Its messages are not events of the world.
        let (quiet, _) = channel();
        let mut screen = Program::start(c, "screen", &quiet)
            .map_err(|_| DriverError::Refused("Xvfb is needed for an app with a window: install it".into()))?;
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            let mut probe = self.space.command(Side::Device, "xdotool");
            probe.arg("getdisplaygeometry").env("DISPLAY", DISPLAY).stdout(Stdio::null()).stderr(Stdio::null());
            if probe.status().is_ok_and(|s| s.success()) {
                break;
            }
            if screen.ended().is_some() || Instant::now() > limit {
                return Err(DriverError::Refused("the virtual screen did not start: run `fauxphone doctor`".into()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.screen = Some(screen);
        Ok(())
    }

    fn start_service(&mut self, service: &ServiceSpec) -> Result<()> {
        let command = self.command(Side::Services, &service.command, &service.env)?;
        let mut program = Program::start(command, &service.name, &self.lines_in)?;
        if let Some(port) = service.ready_port {
            let limit = Instant::now() + Duration::from_secs(20);
            while !self.space.listening(port) {
                if let Some(status) = program.ended() {
                    let said: Vec<String> = self.lines.try_iter().map(|l| l.text).collect();
                    return Err(DriverError::Refused(format!(
                        "{} ended ({status}): {}",
                        service.name,
                        said.join(" | ")
                    )));
                }
                if Instant::now() > limit {
                    return Err(DriverError::Refused(format!("{} does not listen on port {port}", service.name)));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        self.services.insert(service.name.clone(), program);
        Ok(())
    }

    fn app(&mut self) -> Result<&mut Program> {
        // A tap on an app that is not running does nothing on a phone either, but here it is a mistake in the scenario
        // or the consequence of a crash; the events show which one.
        self.app.as_mut().ok_or_else(|| DriverError::Broken("the app is not running".into()))
    }

    /// Changes the lines read until now into events.
    fn collect(&mut self) {
        while let Ok(line) = self.lines.try_recv() {
            let at = self.clock.at(line.stamp);
            let parsed =
                line.text.strip_prefix(PREFIX).and_then(|json| serde_json::from_str::<Map<String, Value>>(json).ok());
            let Some(mut data) = parsed else {
                self.waiting.push(Event::new(at, line.source, "log").with("line", line.text));
                continue;
            };
            let kind =
                data.remove("event").and_then(|k| k.as_str().map(String::from)).unwrap_or_else(|| "event".into());
            if kind == "ui" && line.source == APP {
                self.note_element(&data);
            } else {
                self.waiting.push(Event { at, source: line.source, kind, data });
            }
        }
    }

    /// `{"event":"ui","id":"stop","text":"Stop","bounds":[left,top,right,bottom]}`; without bounds the element is gone.
    fn note_element(&mut self, data: &Map<String, Value>) {
        let text = |k: &str| data.get(k).and_then(Value::as_str).map(String::from);
        let Some(id) = text("id") else { return };
        let bounds: Option<Vec<i32>> = data
            .get("bounds")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|n| n.as_f64()).map(|n| n as i32).collect());
        match bounds.and_then(|b| <[i32; 4]>::try_from(b).ok()) {
            Some(bounds) => {
                self.ui.insert(id.clone(), UiNode { id: Some(id), text: text("text"), bounds, children: vec![] });
            }
            None => {
                self.ui.remove(&id);
            }
        }
    }

    /// Notices programs that ended by themselves.
    fn look_for_ends(&mut self) {
        let mut ended = vec![];
        if let Some(status) = self.app.as_mut().and_then(Program::ended) {
            self.app = None;
            ended.push((APP.to_string(), status));
        }
        self.services.retain(|name, p| match p.ended() {
            Some(status) => {
                ended.push((name.clone(), status));
                false
            }
            None => true,
        });
        for (source, status) in ended {
            // Its last lines may still be on their way.
            std::thread::sleep(Duration::from_millis(5));
            self.collect();
            let event = exited(self.clock.now(), source, status, false);
            self.waiting.push(event);
        }
    }

    fn end_app(&mut self, end: impl FnOnce(&mut Program)) {
        self.look_for_ends();
        self.ui.clear();
        if let Some(mut app) = self.app.take() {
            end(&mut app);
            self.collect();
            if let Some(status) = app.ended() {
                self.waiting.push(exited(self.clock.now(), APP.into(), status, true));
            }
        }
    }

    fn xdotool(&mut self, args: &[&str]) -> Result<()> {
        let mut c = self.space.command(Side::Device, "xdotool");
        let out = c.args(args).env("DISPLAY", DISPLAY).stdin(Stdio::null()).output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(DriverError::Broken(format!("xdotool failed: {}", String::from_utf8_lossy(&out.stderr).trim())))
    }

    /// A program may talk before its window is on the screen (Flutter draws the first picture, then shows it), and a click
    /// before that is lost without a trace.
    fn wait_for_window(&mut self) -> Result<()> {
        let limit = Instant::now() + Duration::from_secs(5);
        while !self.window_shown {
            self.window_shown = self.xdotool(&["search", "--onlyvisible", "--class", "."]).is_ok();
            if !self.window_shown {
                if Instant::now() > limit {
                    return Err(DriverError::Broken("the app has no window on the screen".into()));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }

    fn write_action(&mut self, action: &Action) -> Result<()> {
        let line = action.to_string();
        self.app()?.send(&line)
    }
}

fn exited(at: Time, source: String, status: ExitStatus, expected: bool) -> Event {
    use std::os::unix::process::ExitStatusExt;
    // `nsenter` ends with the same signal as the program, or with 128 + the signal.
    let signal = status.signal().or(status.code().filter(|c| *c > 128).map(|c| c - 128));
    let event = Event::new(at, source, "exited").with("expected", expected).with("ok", status.success());
    match (signal, status.code()) {
        (Some(s), _) => event.with("signal", s),
        (None, code) => event.with("code", code.unwrap_or(-1)),
    }
}

impl Session for LinuxSession {
    fn now(&self) -> Time {
        self.clock.now()
    }

    fn advance_to(&mut self, time: Time) -> Result<()> {
        loop {
            let left = self.clock.left(time);
            if left.is_zero() {
                return Ok(());
            }
            // Not when there is only a moment left: looking takes a few milliseconds.
            if self.last_look.elapsed() > LOOK && left > Duration::from_millis(50) {
                self.last_look = Instant::now();
                let used = self.space.memory() >> 20;
                if used > self.spec.memory_mb {
                    let limit = self.spec.memory_mb;
                    return Err(DriverError::Refused(format!(
                        "the world uses {used} MB of memory, the limit is {limit} MB"
                    )));
                }
            }
            std::thread::sleep(self.clock.left(time).min(LOOK));
        }
    }

    fn events(&mut self) -> Result<Vec<Event>> {
        self.collect();
        self.look_for_ends();
        let spoke = self.waiting.iter().any(|e| e.source == APP && e.kind != "exited");
        let depends_on_clock = self.spec.speed > 1 || self.spec.start_wall_s.is_some();
        if spoke && depends_on_clock && self.clock.attached() == self.attached_before_launch {
            return Err(DriverError::Refused(
                "the app did not load the clock library (is it linked statically?): use speed 1 and no start_wall_s"
                    .into(),
            ));
        }
        self.waiting.sort_by_key(|e| e.at);
        Ok(std::mem::take(&mut self.waiting))
    }

    fn launch(&mut self) -> Result<()> {
        if self.app.is_some() {
            return Ok(());
        }
        let AppSpec { command, env, .. } = self.spec.app.clone();
        self.attached_before_launch = self.clock.attached();
        self.window_shown = false;
        let command = self.command(Side::Device, &command, &env)?;
        self.app = Some(Program::start(command, APP, &self.lines_in)?);
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        // Two real seconds: the program may really need them, whatever the speed of its clock.
        self.end_app(|p| p.stop(Duration::from_secs(2)));
        Ok(())
    }

    fn kill(&mut self) -> Result<()> {
        self.end_app(Program::kill);
        Ok(())
    }

    fn tap(&mut self, target: &Target) -> Result<()> {
        if self.spec.app.input == InputMode::Stdin {
            return self.write_action(&Action::Tap { target: target.clone() });
        }
        self.app()?;
        self.collect();
        let place = self.ui_tree()?.find(target);
        let (x, y) = place.ok_or_else(|| DriverError::Broken(format!("{target:?} is not on the screen")))?;
        self.wait_for_window()?;
        self.xdotool(&["mousemove", &x.to_string(), &y.to_string(), "click", "1"])
    }

    fn text(&mut self, text: &str) -> Result<()> {
        if self.spec.app.input == InputMode::Stdin {
            return self.write_action(&Action::Text { text: text.into() });
        }
        self.xdotool(&["type", "--", text])
    }

    fn key(&mut self, key: Key) -> Result<()> {
        if self.spec.app.input == InputMode::Stdin {
            return self.write_action(&Action::Key { key });
        }
        match key {
            Key::Enter => self.xdotool(&["key", "Return"]),
            Key::Back => self.xdotool(&["key", "Escape"]),
            Key::Home => Err(DriverError::Unsupported(Capability::Lifecycle)),
        }
    }

    fn screenshot(&mut self) -> Result<Vec<u8>> {
        if self.screen.is_none() {
            return Err(DriverError::Unsupported(Capability::Screen));
        }
        let mut c = self.space.command(Side::Device, "import");
        let out = c.args(["-window", "root", "png:-"]).env("DISPLAY", DISPLAY).stdin(Stdio::null()).output()?;
        if out.status.success() { Ok(out.stdout) } else { Err(DriverError::Broken("no picture of the screen".into())) }
    }

    fn ui_tree(&mut self) -> Result<UiNode> {
        Ok(UiNode { bounds: [0, 0, 1280, 720], children: self.ui.values().cloned().collect(), ..Default::default() })
    }

    fn usage(&mut self) -> Result<Usage> {
        Ok(Usage { memory_bytes: self.space.memory(), disk_bytes: folder_size(&self.spec.dir) })
    }

    fn clock(&mut self) -> Option<&mut dyn ClockControl> {
        Some(self)
    }

    fn network(&mut self) -> Option<&mut dyn NetworkControl> {
        Some(self)
    }

    fn services(&mut self) -> Option<&mut dyn ServiceControl> {
        Some(self)
    }
}

impl ClockControl for LinuxSession {
    fn jump(&mut self, by_ms: i64) -> Result<()> {
        self.clock.jump(by_ms);
        Ok(())
    }
}

impl NetworkControl for LinuxSession {
    fn set(&mut self, state: &Network) -> Result<()> {
        if *state != self.network {
            self.space.network(state, self.spec.speed, self.spec.seed)?;
            self.network = state.clone();
        }
        Ok(())
    }
}

impl ServiceControl for LinuxSession {
    fn start(&mut self, name: &str) -> Result<()> {
        if self.services.contains_key(name) {
            return Ok(());
        }
        let spec = self.spec.services.iter().find(|s| s.name == name).cloned();
        self.start_service(&spec.ok_or_else(|| DriverError::Refused(format!("no service is called {name}")))?)
    }

    fn stop(&mut self, name: &str) -> Result<()> {
        if let Some(mut p) = self.services.remove(name) {
            p.kill();
        }
        Ok(())
    }

    fn send(&mut self, name: &str, line: &str) -> Result<()> {
        let p = self.services.get_mut(name).ok_or_else(|| DriverError::Broken(format!("{name} is not running")))?;
        p.send(line)
    }
}

fn folder_size(dir: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}
