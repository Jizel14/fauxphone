//! The `fauxphone` command.

mod project;
mod report;

use fauxphone_core::capsule::{Capsule, FORMAT, fingerprint, minimise};
use fauxphone_core::driver::DeviceDriver;
use fauxphone_core::futures::plan;
use fauxphone_core::lab::{Lab, RunResult, ScenarioResult, trace, trace_by_source};
use fauxphone_core::redact::Redactor;
use fauxphone_linux::LinuxDriver;
use fauxphone_model::{AppSpec, Scenario, ServiceSpec, Verdict};
use project::Project;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const HELP: &str = "\
fauxphone: try many futures of an app from one moment, and replay a bug

  fauxphone doctor                    look at this computer, change nothing
  fauxphone run SCENARIO...           run the futures; when one fails, write a short capsule
  fauxphone prove SCENARIO...         check that a scenario is green on the good build and red on each bad one
  fauxphone repeat N SCENARIO         run one future N times and count the different timelines
  fauxphone replay CAPSULE            run a failure again

Options
  --project FILE    use this file instead of the nearest fauxphone.toml above the scenario
  --build NAME      build of the app (default: the first one that is not bad)
  --jobs N          worlds at the same time (default 2)
  --future N        only this future (for repeat: default 0)
  --json FILE       write the full result
  --junit FILE      write a JUnit report
  --out DIR         folder for capsules (default: fauxphone-out next to fauxphone.toml)
  --no-shrink       do not look for a shorter failure

Exit code: 0 pass, 1 fail, 2 wrong usage, 3 could not check
";

/// Runs of a shorter sequence that are tried for one failure.
const SHRINK_BUDGET: usize = 40;
const CONFIRM: u32 = 3;

#[derive(Default)]
struct Options {
    words: Vec<String>,
    project: Option<PathBuf>,
    build: Option<String>,
    jobs: Option<usize>,
    future: Option<u32>,
    json: Option<PathBuf>,
    junit: Option<PathBuf>,
    out: Option<PathBuf>,
    no_shrink: bool,
}

fn main() -> ExitCode {
    match options(std::env::args().skip(1)).and_then(command) {
        Ok(verdict) => ExitCode::from(verdict.exit_code()),
        Err(message) => {
            eprintln!("fauxphone: {message}");
            ExitCode::from(2)
        }
    }
}

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args;
    // Files are given from where the user is; the commands later run from the folder of the project.
    let here = |p: String| std::path::absolute(p).map_err(|e| e.to_string());
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        let number = |v: String| v.parse::<u32>().map_err(|_| format!("{v} is not a number"));
        match a.as_str() {
            "--project" => o.project = Some(here(value()?)?),
            "--build" => o.build = Some(value()?),
            "--jobs" => o.jobs = Some(number(value()?)?.max(1) as usize),
            "--future" => o.future = Some(number(value()?)?),
            "--json" => o.json = Some(here(value()?)?),
            "--junit" => o.junit = Some(here(value()?)?),
            "--out" => o.out = Some(here(value()?)?),
            "--no-shrink" => o.no_shrink = true,
            "-h" | "--help" => o.words.insert(0, "help".into()),
            _ if a.starts_with('-') => return Err(format!("unknown option {a}\n\n{HELP}")),
            _ => o.words.push(a),
        }
    }
    Ok(o)
}

fn command(o: Options) -> Result<Verdict, String> {
    let words: Vec<&str> = o.words.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] | ["help", ..] => {
            print!("{HELP}");
            Ok(Verdict::Pass)
        }
        ["doctor"] => Ok(doctor()),
        ["run", files @ ..] if !files.is_empty() => run(&o, files),
        ["prove", files @ ..] if !files.is_empty() => prove(&o, files),
        ["repeat", n, file] => repeat(&o, n.parse().map_err(|_| format!("{n} is not a number"))?, file),
        ["replay", file] => replay(&o, file),
        _ => Err(format!("wrong usage\n\n{HELP}")),
    }
}

fn driver(name: &str) -> Result<Box<dyn DeviceDriver>, String> {
    match name {
        "linux" => Ok(Box::new(LinuxDriver)),
        _ => Err(format!("no driver is called {name}; there is: linux")),
    }
}

fn doctor() -> Verdict {
    let mut verdict = Verdict::Pass;
    println!("linux driver");
    for c in LinuxDriver.doctor() {
        let (mark, text) = match (&c.result, c.required) {
            (Ok(t), _) => ("ok      ", t),
            (Err(t), true) => {
                verdict = Verdict::CouldNotCheck;
                ("MISSING ", t)
            }
            (Err(t), false) => ("optional", t),
        };
        println!("  {mark} {}: {text}", c.name);
    }
    verdict
}

/// A project ready to run: its folder is the current folder.
struct Setup {
    project: Project,
    driver: Box<dyn DeviceDriver>,
    services: Vec<ServiceSpec>,
    secrets: BTreeMap<String, String>,
    out: PathBuf,
    jobs: usize,
}

impl Setup {
    fn new(o: &Options, near: &Path) -> Result<Setup, String> {
        let file = o.project.clone().map_or_else(|| Project::find(near), Ok)?;
        let project = Project::read(&file)?;
        let root = file.parent().unwrap_or(Path::new("/"));
        std::env::set_current_dir(root).map_err(|e| e.to_string())?;
        let secrets = project.secrets()?;
        let mut services = project.services.clone();
        services.iter_mut().for_each(|s| s.env.extend(secrets.clone()));
        let out = o.out.clone().unwrap_or_else(|| root.join("fauxphone-out"));
        clean_old_worlds(&out.join("worlds"));
        Ok(Setup { driver: driver(&project.driver)?, project, services, secrets, out, jobs: o.jobs.unwrap_or(2) })
    }

    fn app(&self, build: &project::Build) -> AppSpec {
        let mut app = self.project.app(build);
        app.env.extend(self.secrets.clone());
        app
    }

    fn lab<'a>(&'a self, app: &'a AppSpec, services: &'a [ServiceSpec], scenario: &'a Scenario) -> Lab<'a> {
        Lab {
            driver: &*self.driver,
            app,
            services,
            scenario,
            work_dir: self.out.join("worlds"),
            memory_mb: self.project.memory_mb,
            redactor: Redactor::new(self.secrets.values().cloned()),
            jobs: self.jobs,
        }
    }
}

/// A folder is left behind only when Fauxphone itself was killed. Its name holds the number of that process.
fn clean_old_worlds(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let owner = name.strip_prefix("world-").and_then(|n| n.split('-').next()).and_then(|n| n.parse::<u32>().ok());
        if owner.is_some_and(|pid| !Path::new(&format!("/proc/{pid}")).exists()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn folder_of(file: &Path) -> &Path {
    file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// Reads the scenarios first, since preparing the project changes the current folder.
fn load(o: &Options, files: &[&str]) -> Result<(Setup, Vec<Scenario>), String> {
    let scenarios = files.iter().map(|f| project::read_scenario(Path::new(f))).collect::<Result<Vec<_>, _>>()?;
    Ok((Setup::new(o, folder_of(Path::new(files[0])))?, scenarios))
}

fn run(o: &Options, files: &[&str]) -> Result<Verdict, String> {
    let (setup, scenarios) = load(o, files)?;
    let build = setup.project.build(o.build.as_deref())?;
    let mut results = vec![];
    for scenario in &scenarios {
        results.push(run_scenario(&setup, build, scenario, o, !o.no_shrink)?);
    }
    write_reports(o, &results)?;
    Ok(Verdict::all(results.iter().map(|r| r.verdict)))
}

fn run_scenario(
    setup: &Setup,
    build: &project::Build,
    scenario: &Scenario,
    o: &Options,
    shrink: bool,
) -> Result<ScenarioResult, String> {
    let app = setup.app(build);
    let lab = setup.lab(&app, &setup.services, scenario);
    let mut plans = plan(scenario);
    if let Some(n) = o.future {
        plans.retain(|p| p.index == n);
    }
    println!("{} on build {}", scenario.name, build.name);
    let start = Instant::now();
    let result = lab.run(&plans, &|r| println!("{}", report::future_line(r)));
    print!("{}", report::summary(&result));
    println!("  {:.1} s", start.elapsed().as_secs_f64());
    if shrink {
        // One capsule per broken rule, from the future with the fewest steps.
        let mut failed: Vec<&RunResult> = result.runs.iter().filter(|r| r.verdict == Verdict::Fail).collect();
        failed.sort_by_key(|r| r.plan.steps.len());
        let mut seen = BTreeSet::new();
        for r in failed {
            if let Some((rule, _)) = r.broken_rule()
                && seen.insert(rule)
            {
                make_capsule(setup, &lab, build, r)?;
            }
        }
    }
    Ok(result)
}

fn make_capsule(setup: &Setup, lab: &Lab, build: &project::Build, failed: &RunResult) -> Result<(), String> {
    println!("\n  looking for a shorter version of {}", report::future_name(failed).trim());
    let Some(short) = minimise(lab, failed, SHRINK_BUDGET, CONFIRM) else {
        println!("  it did not fail when it was run again: no capsule. The failure is in the JSON result.");
        return Ok(());
    };
    let (rule, message) = short.result.broken_rule().map(|(r, m)| (r.to_string(), m.to_string())).unwrap_or_default();
    // Without the values of the secrets: a replay takes them from the environment again.
    let app = setup.project.app(build);
    let services = setup.project.services.clone();
    let capsule = Capsule {
        format: FORMAT,
        written_by: env!("CARGO_PKG_VERSION").into(),
        build: build.name.clone(),
        files: fingerprints(&app, &services),
        app,
        services,
        driver: lab.driver.info(&fauxphone_model::WorldSpec {
            app: lab.app.clone(),
            services: vec![],
            speed: lab.scenario.speed,
            start_wall_s: None,
            seed: 0,
            dir: PathBuf::new(),
            memory_mb: 0,
        }),
        scenario: short.scenario,
        plan: short.result.plan.clone(),
        rule,
        message,
        events: short.result.events.clone(),
        shrinking: short.shrinking,
    };
    print!("{}", report::capsule(&capsule));
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
    let name = format!("{}-{}-{}.capsule.json", clean(&capsule.scenario.name), clean(&build.name), capsule.plan.index);
    let file = setup.out.join(name);
    write(&file, &serde_json::to_string_pretty(&capsule).map_err(|e| e.to_string())?)?;
    println!("  capsule: {}\n", file.display());
    Ok(())
}

/// Fingerprints of the files named in the commands and in `files`. Names that are not files (`sh`, options) are left out.
fn fingerprints(app: &AppSpec, services: &[ServiceSpec]) -> BTreeMap<String, String> {
    let words = app.command.iter().chain(services.iter().flat_map(|s| &s.command)).cloned();
    let words = words.chain(app.files.iter().map(|f| f.display().to_string()));
    words
        .filter_map(|w| {
            let print = fingerprint(&std::fs::read(&w).ok()?);
            Some((w, print))
        })
        .collect()
}

fn prove(o: &Options, files: &[&str]) -> Result<Verdict, String> {
    let (setup, scenarios) = load(o, files)?;
    let good = setup.project.build(o.build.as_deref())?;
    let bad: Vec<_> = setup.project.builds.iter().filter(|b| b.bad).collect();
    if bad.is_empty() {
        println!("no build is marked `bad = true` in {}: nothing can be proven", project::FILE);
        return Ok(Verdict::CouldNotCheck);
    }
    let mut results = vec![];
    let mut verdicts = vec![];
    for scenario in &scenarios {
        let green = run_scenario(&setup, good, scenario, o, false)?;
        let mut verdict = green.verdict;
        results.push(green);
        for b in &bad {
            let red = run_scenario(&setup, b, scenario, o, false)?;
            // Not seeing a known bug is a failure of the scenario; not being able to look is only a doubt.
            let caught = match red.verdict {
                Verdict::Fail => Verdict::Pass,
                Verdict::Pass => Verdict::Fail,
                Verdict::CouldNotCheck => Verdict::CouldNotCheck,
            };
            println!("  build {}: {}", b.name, if caught == Verdict::Pass { "caught" } else { "NOT CAUGHT" });
            verdict = Verdict::all([verdict, caught]);
            results.push(red);
        }
        let word = if verdict == Verdict::Pass { "PROVEN" } else { "NOT PROVEN" };
        println!("{word}: {}\n", scenario.name);
        verdicts.push(verdict);
    }
    write_reports(o, &results)?;
    Ok(Verdict::all(verdicts))
}

fn repeat(o: &Options, n: usize, file: &str) -> Result<Verdict, String> {
    let (setup, scenarios) = load(o, &[file])?;
    let scenario = &scenarios[0];
    let build = setup.project.build(o.build.as_deref())?;
    let app = setup.app(build);
    let index = o.future.unwrap_or(0);
    let plan = plan(scenario).into_iter().find(|p| p.index == index).ok_or(format!("there is no future {index}"))?;
    let plans = vec![plan; n];
    let start = Instant::now();
    let result = setup.lab(&app, &setup.services, scenario).run(&plans, &|_| {});
    let checked: Vec<&RunResult> = result.runs.iter().filter(|r| r.verdict != Verdict::CouldNotCheck).collect();

    println!(
        "{}, future {index}, build {}: {n} runs in {:.1} s",
        scenario.name,
        build.name,
        start.elapsed().as_secs_f64()
    );
    let doubts = n - checked.len();
    if doubts > 0 {
        let why = result.runs.iter().find_map(|r| r.doubt.clone()).unwrap_or_default();
        println!("  {doubts} runs could not be checked, for example: {why}");
    }
    let verdicts = groups(checked.iter().map(|r| r.verdict.to_string()));
    let whole = groups(checked.iter().map(|r| trace(&r.events)));
    let by_source = groups(checked.iter().map(|r| trace_by_source(&r.events)));
    let largest = |g: &[usize]| g.first().copied().unwrap_or(0);
    println!("  same verdict:                       {} of {n}", largest(&verdicts));
    println!("  same timeline, all sources mixed:   {} of {n} ({} different)", largest(&whole), whole.len());
    println!("  same timeline, each source alone:   {} of {n} ({} different)", largest(&by_source), by_source.len());
    write_reports(o, std::slice::from_ref(&result))?;
    // The command answers "is it repeatable?", not "is the app right?".
    Ok(match (doubts, by_source.len()) {
        _ if n == 0 => Verdict::CouldNotCheck,
        (1.., _) => Verdict::CouldNotCheck,
        (0, 1) => Verdict::Pass,
        _ => Verdict::Fail,
    })
}

/// Sizes of the groups of equal items, largest first.
fn groups<T: Ord>(items: impl Iterator<Item = T>) -> Vec<usize> {
    let mut map: BTreeMap<T, usize> = BTreeMap::new();
    items.for_each(|i| *map.entry(i).or_default() += 1);
    let mut sizes: Vec<usize> = map.into_values().collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes
}

/// Runs the capsule and answers like a test: 1 when the bug is still there, 0 when the rules hold.
fn replay(o: &Options, file: &str) -> Result<Verdict, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let capsule: Capsule = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    if capsule.format != FORMAT {
        return Err(format!("{file}: format {} is not known by this version", capsule.format));
    }
    let setup = Setup::new(o, folder_of(Path::new(file)))?;
    let mut app = match &o.build {
        Some(name) => setup.project.app(setup.project.build(Some(name))?),
        None => capsule.app.clone(),
    };
    let now = fingerprints(&app, &capsule.services);
    app.env.extend(setup.secrets.clone());
    let mut services = capsule.services.clone();
    services.iter_mut().for_each(|s| s.env.extend(setup.secrets.clone()));

    let result = setup.lab(&app, &services, &capsule.scenario).run(std::slice::from_ref(&capsule.plan), &|_| {});
    let r = &result.runs[0];
    print!("{}{}", report::timeline(&r.events), report::rules(r));
    if let Some(d) = &r.doubt {
        println!("  could not check: {d}");
    }
    println!(
        "  programs: {}",
        if now == capsule.files { "the same as in the capsule" } else { "changed since the capsule" }
    );
    let (before, after) = (trace_by_source(&capsule.events), trace_by_source(&r.events));
    println!(
        "  timeline: {}",
        if before == after { "the same as in the capsule" } else { "not the same as in the capsule" }
    );
    let same = r.broken_rule().is_some_and(|(rule, _)| rule == capsule.rule);
    println!(
        "{}",
        match (same, r.verdict) {
            (true, _) => "REPRODUCED",
            (false, Verdict::Fail) => "ANOTHER RULE IS BROKEN",
            (false, Verdict::Pass) => "NOT REPRODUCED: the rules hold",
            _ => "COULD NOT CHECK",
        }
    );
    write_reports(o, std::slice::from_ref(&result))?;
    Ok(r.verdict)
}

fn write_reports(o: &Options, results: &[ScenarioResult]) -> Result<(), String> {
    if let Some(f) = &o.json {
        write(f, &serde_json::to_string_pretty(results).map_err(|e| e.to_string())?)?;
    }
    if let Some(f) = &o.junit {
        write(f, &report::junit(results))?;
    }
    Ok(())
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(folder_of(file))
        .and_then(|()| std::fs::write(file, text))
        .map_err(|e| format!("{}: {e}", file.display()))
}
