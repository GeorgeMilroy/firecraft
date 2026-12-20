//! `package verify mac-app` (UX-007): the desktop app, started from the mounted disk image, as a
//! Mac user meets it. It is driven only through `/usr/bin/osascript` and System Events, which
//! read and press what the user sees through the Accessibility interface, and it requires:
//!
//! 1. a window within 60 seconds: a standard window (`AXStandardWindow`) titled `FireCraft`, with
//!    the three native window buttons (close, minimize, and zoom or full screen);
//! 2. the menu bar of the Apple menu and the application menu, titled `FireCraft`, whose items
//!    include About, Hide, Hide Others, Show All and Quit, with the product's name where they
//!    carry one, and Command-H and Command-Q as the keys of Hide and Quit;
//! 3. Command-M minimizes the window, which is then restored and raised, as a click on it in the
//!    Dock does;
//! 4. Command-W ends the app with exit status 0;
//! 5. started again, Command-H hides the app, which is then shown again with its window; the
//!    menu's About item opens the system's About panel, which shows the trademark notice of the
//!    README (PRD-041); and Command-Q ends the app with exit status 0.
//!
//! A step that fails after the menu was read does not end the run where the steps after it can
//! still say something: the run goes on, and fails at its end with every failed step and all
//! that was observed, so that one run of a workflow tells everything it can. When Command-H does
//! not hide the app, the menu's own Hide item is chosen, which tells a key that did not arrive
//! from an app that cannot be hidden on that machine.
//!
//! The process is always named by its unix id, never by its name, so that no other program is
//! read or pressed. Every wait is bounded. The app runs with a private home folder for what it
//! writes (its log goes under `$HOME/Library/Logs`), and on every way out, failure, panic or
//! timeout, it is ended through the handle of the process this command started, then the image
//! is detached.
//!
//! A failure names the step, what `osascript` printed (both streams, the paths of this machine
//! replaced) and what was expected, because in a workflow that message becomes the public
//! annotation through which the job is diagnosed. When the runner refuses UI scripting itself,
//! the message says so, apart from a fault of the app. On success the whole record of what was
//! read is repeated as a public notice.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::macos::{self, APP, EXECUTABLE};
use super::{Names, PRODUCT};
use crate::{annotations, process};

/// The step, as messages name it.
const STEP: &str = "verify mac-app";
/// How long the app may take to show its window.
const WINDOW_WAIT: Duration = Duration::from_secs(60);
/// How long a window or process takes to change state after a key or a command.
const STATE_WAIT: Duration = Duration::from_secs(15);
/// How long the app may take to end after Command-W or Command-Q.
const EXIT_WAIT: Duration = Duration::from_secs(30);
/// How long one run of `osascript` may take.
const SCRIPT_WAIT: Duration = Duration::from_secs(30);
/// The pause between two readings while waiting.
const POLL: Duration = Duration::from_millis(250);
/// `osascript` itself, by its full path: the runner grants the Accessibility service to that file.
const OSASCRIPT: &str = "/usr/bin/osascript";

/// The application menu's items that carry a name, in order, as the window toolkit builds them;
/// `{}` stands for the product's name.
const APP_MENU: &[&str] = &["About {}", "Hide {}", "Hide Others", "Show All", "Quit {}"];

// The scripts. Each takes the unix id of the app's process and returns the text of one small
// AppleScript that answers with one value or one flat list, which `osascript` prints in its
// human-readable form (see [`parse`]).

/// The opening lines of every script: System Events, and the app's process by its unix id.
fn opening(pid: u32) -> String {
    format!("tell application \"System Events\"\n\tset p to first process whose unix id is {pid}\n")
}

/// The number of windows, then, when there is one, the first window's subrole and title and the
/// subroles of its buttons.
pub fn window_script(pid: u32) -> String {
    format!(
        "{}\tif (count of windows of p) is 0 then return {{0}}\n\tset w to window 1 of p\n\treturn \
         {{count of windows of p, subrole of w, name of w}} & (subrole of every button of w)\nend \
         tell",
        opening(pid)
    )
}

/// The names of the menu bar's items.
pub fn menu_bar_script(pid: u32) -> String {
    format!(
        "{}\treturn name of every menu bar item of menu bar 1 of p\nend tell",
        opening(pid)
    )
}

/// The names of the application menu's items (the second item of the menu bar).
pub fn app_menu_script(pid: u32) -> String {
    format!(
        "{}\treturn name of every menu item of menu 1 of menu bar item 2 of menu bar 1 of p\nend \
         tell",
        opening(pid)
    )
}

/// The key of each of the application menu's items (`AXMenuItemCmdChar`), in the same order.
pub fn app_menu_keys_script(pid: u32) -> String {
    format!(
        "{}\treturn value of attribute \"AXMenuItemCmdChar\" of every menu item of menu 1 of menu \
         bar item 2 of menu bar 1 of p\nend tell",
        opening(pid)
    )
}

/// Brings the app to the front and answers whether it is frontmost.
pub fn activate_script(pid: u32) -> String {
    format!(
        "{}\tset frontmost of p to true\n\treturn frontmost of p\nend tell",
        opening(pid)
    )
}

/// Presses Command and `key`, only while the app is frontmost, so that the key never reaches
/// another program; answers whether it was pressed.
pub fn command_key_script(pid: u32, key: char) -> String {
    format!(
        "{}\tif frontmost of p is false then return false\n\tkeystroke \"{key}\" using command \
         down\n\treturn true\nend tell",
        opening(pid)
    )
}

/// Whether the first window is minimized (`AXMinimized`).
pub fn minimized_script(pid: u32) -> String {
    format!(
        "{}\treturn value of attribute \"AXMinimized\" of window 1 of p\nend tell",
        opening(pid)
    )
}

/// Restores the first window from the Dock and answers whether it is still minimized.
pub fn restore_script(pid: u32) -> String {
    format!(
        "{}\tset value of attribute \"AXMinimized\" of window 1 of p to false\n\treturn value of \
         attribute \"AXMinimized\" of window 1 of p\nend tell",
        opening(pid)
    )
}

/// Raises the first window, as a click on it does, and answers that it was asked.
pub fn raise_script(pid: u32) -> String {
    format!(
        "{}\tperform action \"AXRaise\" of window 1 of p\n\treturn true\nend tell",
        opening(pid)
    )
}

/// Whether the first window is the app's main window (`AXMain`), the one that takes its keys.
pub fn main_script(pid: u32) -> String {
    format!(
        "{}\treturn value of attribute \"AXMain\" of window 1 of p\nend tell",
        opening(pid)
    )
}

/// Whether the app is visible (not hidden).
pub fn visible_script(pid: u32) -> String {
    format!("{}\treturn visible of p\nend tell", opening(pid))
}

/// Shows the hidden app, brings it to the front and answers whether it is visible.
pub fn show_script(pid: u32) -> String {
    format!(
        "{}\tset visible of p to true\n\tset frontmost of p to true\n\treturn visible of p\nend \
         tell",
        opening(pid)
    )
}

/// Chooses the application menu's item at `position` (counted from 1), as a click on it would.
pub fn choose_item_script(pid: u32, position: usize) -> String {
    format!(
        "{}\tclick menu item {position} of menu 1 of menu bar item 2 of menu bar 1 of p\n\treturn \
         true\nend tell",
        opening(pid)
    )
}

/// The unix id of the process that is frontmost: read to tell, after a key that did nothing,
/// whether the app was in front. Only the id is read, never a name.
pub fn frontmost_id_script() -> String {
    String::from(
        "tell application \"System Events\"\n\treturn unix id of first process whose frontmost is \
         true\nend tell",
    )
}

/// Whether the application menu's item at `position` (counted from 1) is enabled.
pub fn item_enabled_script(pid: u32, position: usize) -> String {
    format!(
        "{}\treturn enabled of menu item {position} of menu 1 of menu bar item 2 of menu bar 1 of \
         p\nend tell",
        opening(pid)
    )
}

/// Every text the app's windows show: their static texts and the text areas inside their scroll
/// areas, which is where the system's About panel shows the bundle's credits.
pub fn window_texts_script(pid: u32) -> String {
    format!(
        "{}\tset found to {{}}\n\trepeat with w in windows of p\n\t\ttry\n\t\t\tset found to found \
         & (value of every static text of w)\n\t\tend try\n\t\ttry\n\t\t\tset found to found & \
         (value of every text area of every scroll area of w)\n\t\tend try\n\tend repeat\n\treturn \
         found\nend tell",
        opening(pid)
    )
}

/// Whether `texts`, as `osascript` printed them, hold `notice`, however the lines are broken.
pub fn holds_notice(texts: &str, notice: &str) -> bool {
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat(texts).contains(&flat(notice))
}

// What `osascript` prints.

/// One value as `osascript` prints it in its human-readable form: text without quotes, `true`
/// or `false`, or `missing value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Bool(bool),
    Missing,
}

impl Value {
    fn of(token: &str) -> Self {
        match token {
            "true" => Self::Bool(true),
            "false" => Self::Bool(false),
            "missing value" => Self::Missing,
            text => Self::Text(text.to_owned()),
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Bool(_) | Self::Missing => None,
        }
    }
}

/// The values of what `osascript` printed for one value or one flat list: a list prints as its
/// items joined by `, `, the whole followed by a line break; an empty list prints nothing. No
/// name read here contains `, `.
pub fn parse(stdout: &str) -> Vec<Value> {
    let line = stdout.trim_end_matches(['\n', '\r']);
    if line.is_empty() {
        return Vec::new();
    }
    line.split(", ").map(Value::of).collect()
}

/// Whether `osascript` failed because the runner does not let it script the interface: the
/// Accessibility service or Apple events to System Events are not granted. That is no fault of
/// the app. The error -1719 alone also means an index that does not exist, so it counts only
/// with System Events' text about assistive access.
pub fn refused(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    text.contains("not allowed assistive access")
        || text.contains("not allowed to send keystrokes")
        || text.contains("not authorized to send apple events")
        || ["(-25211)", "(-10827)", "(-1743)"]
            .iter()
            .any(|code| text.contains(code))
}

/// What one run of `osascript` printed, and whether it succeeded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printed {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Printed {
    /// Both streams, as a message quotes them.
    pub fn shown(&self) -> String {
        let quote = |text: &str| text.trim().replace('\n', " / ");
        match (self.stdout.trim().is_empty(), self.stderr.trim().is_empty()) {
            (true, true) => String::from("nothing"),
            (false, true) => format!("`{}`", quote(&self.stdout)),
            (true, false) => format!("error output `{}`", quote(&self.stderr)),
            (false, false) => format!(
                "`{}`, error output `{}`",
                quote(&self.stdout),
                quote(&self.stderr)
            ),
        }
    }
}

/// The message of a step that read something other than what it expected, with what the steps
/// before it observed.
pub fn failure(step: &str, read: &str, expected: &str, seen: &[String]) -> String {
    let mut message = format!("{STEP}: {step}: read {read}; expected {expected}");
    if !seen.is_empty() {
        message.push_str("\nobserved before:\n  ");
        message.push_str(&seen.join("\n  "));
    }
    message
}

/// The message when the runner refused UI scripting.
pub fn refusal(step: &str, printed: &Printed) -> String {
    format!(
        "{STEP}: the runner did not allow UI scripting ({step}): osascript printed {}. System \
         Events needs the Accessibility service and Apple events for /usr/bin/osascript on this \
         runner; this says nothing about the app",
        printed.shown()
    )
}

/// What the window step requires of the answer of [`window_script`], or why it falls short.
/// `None` while there is no window yet.
pub fn check_window(values: &[Value]) -> Option<Result<(), String>> {
    let count = values
        .first()
        .and_then(Value::text)
        .and_then(|count| count.parse::<u32>().ok())?;
    if count == 0 {
        return None;
    }
    let text = |at: usize| values.get(at).and_then(Value::text);
    let mut problems = Vec::new();
    if count != 1 {
        problems.push(format!("{count} windows, not 1"));
    }
    if text(1) != Some("AXStandardWindow") {
        problems.push(String::from("the subrole is not AXStandardWindow"));
    }
    if text(2) != Some(PRODUCT) {
        problems.push(format!("the title is not {PRODUCT}"));
    }
    let buttons: Vec<&str> = values.iter().skip(3).filter_map(Value::text).collect();
    for (wanted, shown) in [
        (&["AXCloseButton"][..], "AXCloseButton"),
        (&["AXMinimizeButton"][..], "AXMinimizeButton"),
        (
            &["AXZoomButton", "AXFullScreenButton"][..],
            "AXZoomButton or AXFullScreenButton",
        ),
    ] {
        if !buttons.iter().any(|button| wanted.contains(button)) {
            problems.push(format!("no button {shown}"));
        }
    }
    Some(if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(", "))
    })
}

/// What the menu bar must hold: the Apple menu, then the application menu titled as the product.
pub fn check_menu_bar(values: &[Value]) -> Result<(), String> {
    let names: Vec<Option<&str>> = values.iter().map(Value::text).collect();
    if names == [Some("Apple"), Some(PRODUCT)] {
        Ok(())
    } else {
        Err(format!("the items Apple, {PRODUCT}"))
    }
}

/// The application menu's items with a name, in order, and their keys: they must include
/// [`APP_MENU`] in that order, with the product's name, and Hide and Quit must have the keys H
/// and Q (`AXMenuItemCmdChar` gives the character as the menu shows it, in either case).
pub fn check_app_menu(names: &[Value], keys: &[Value]) -> Result<(), String> {
    let expected: Vec<String> = APP_MENU
        .iter()
        .map(|item| item.replace("{}", PRODUCT))
        .collect();
    let named: Vec<&str> = names.iter().filter_map(Value::text).collect();
    let mut wanted = expected.iter().peekable();
    for name in &named {
        if wanted.peek().is_some_and(|next| next.as_str() == *name) {
            wanted.next();
        }
    }
    if wanted.peek().is_some() {
        return Err(format!(
            "items that include, in order, {}",
            expected.join(", ")
        ));
    }
    if names.len() != keys.len() {
        return Err(format!(
            "one key for each of the {} items, not {}",
            names.len(),
            keys.len()
        ));
    }
    for (item, key) in [("Hide", 'h'), ("Quit", 'q')] {
        let title = format!("{item} {PRODUCT}");
        let found = names
            .iter()
            .zip(keys)
            .find(|(name, _)| name.text() == Some(title.as_str()))
            .and_then(|(_, key)| key.text());
        if !found.is_some_and(|found| found.eq_ignore_ascii_case(&key.to_string())) {
            return Err(format!("{title} with the key {}", key.to_ascii_uppercase()));
        }
    }
    Ok(())
}

// Running it.

/// The app's process, ended through its handle when dropped, whatever ended the check.
struct Running {
    child: Child,
    /// Where its error output goes, to quote when it ends too early.
    stderr: PathBuf,
}

impl Running {
    /// Starts `executable` with `home` as its home folder.
    fn start(executable: &Path, home: &Path, work: &Path, run: u32) -> Result<Self, String> {
        let stderr = work.join(format!("app-{run}.stderr"));
        let file = std::fs::File::create(&stderr)
            .map_err(|error| format!("{STEP}: cannot create the app's error output: {error}"))?;
        let mut command = Command::new(executable);
        process::remove_variables(&mut command);
        let child = command
            .current_dir(work)
            // The log and anything else the app writes under the home folder stay in the work
            // folder; CFFIXED_USER_HOME does the same for the system's preferences of the app.
            .env("HOME", home)
            .env("CFFIXED_USER_HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(file))
            .spawn()
            .map_err(|error| {
                format!("{STEP}: cannot start {APP}/Contents/MacOS/{EXECUTABLE}: {error}")
            })?;
        Ok(Self { child, stderr })
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// How it ended, if it has.
    fn ended(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// The last lines of its error output.
    fn last_words(&self) -> String {
        let text = std::fs::read_to_string(&self.stderr).unwrap_or_default();
        let lines = super::tail(&text, 10);
        if lines.is_empty() {
            String::from("no error output")
        } else {
            format!("error output `{}`", lines.join(" / "))
        }
    }

    /// Waits at most `wait` for it to end.
    fn wait_exit(&mut self, wait: Duration) -> Option<ExitStatus> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.ended() {
                return Some(status);
            }
            if start.elapsed() >= wait {
                return None;
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.ended().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// Runs one script with `osascript`, at most [`SCRIPT_WAIT`]; each line is one `-e` argument.
fn osascript(script: &str) -> Result<Printed, String> {
    let mut command = Command::new(OSASCRIPT);
    process::remove_variables(&mut command);
    for line in script.lines() {
        command.arg("-e").arg(line);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{STEP}: cannot start {OSASCRIPT}: {error}"))?;
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let out = read(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let err = read(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() < SCRIPT_WAIT => std::thread::sleep(POLL),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    match status {
        Some(status) => Ok(Printed {
            ok: status.success(),
            stdout,
            stderr,
        }),
        None => Err(format!(
            "{STEP}: osascript did not answer within {} s (it printed `{}` and `{}`); a dialog \
             asking for permission may be waiting on the runner",
            SCRIPT_WAIT.as_secs(),
            stdout.trim(),
            stderr.trim()
        )),
    }
}

/// The record of what was read, and the paths of this machine to keep out of it.
struct Probe {
    seen: Vec<String>,
    /// The steps that failed without ending the run: the steps after them still say something.
    failed: Vec<String>,
    machine: Vec<(String, &'static str)>,
}

impl Probe {
    fn new() -> Self {
        Self {
            seen: Vec::new(),
            failed: Vec::new(),
            machine: super::machine_paths(),
        }
    }

    fn note(&mut self, line: String) {
        println!("{STEP}: {line}");
        self.seen.push(line);
    }

    /// Records a step that failed and lets the run go on, so that one run tells everything it
    /// can: `problem` is a failure as [`Probe::fail`] words it, of which the first line (the
    /// step, what was read and what was expected) is kept.
    fn defer(&mut self, problem: &str) {
        let line = problem.lines().next().unwrap_or(problem);
        let line = line
            .strip_prefix(STEP)
            .map_or(line, |rest| rest.trim_start_matches(": "));
        self.note(format!("FAILED: {line}"));
        self.failed.push(line.to_owned());
    }

    /// The outcome of the whole run: every deferred failure with all that was observed.
    fn verdict(&self) -> Result<(), String> {
        if self.failed.is_empty() {
            return Ok(());
        }
        Err(super::redact(
            &format!(
                "{STEP}: {} step(s) failed:\n  {}\nall that was observed:\n  {}",
                self.failed.len(),
                self.failed.join("\n  "),
                self.seen.join("\n  ")
            ),
            &self.machine,
        ))
    }

    fn fail(&self, step: &str, read: &str, expected: &str) -> String {
        super::redact(&failure(step, read, expected, &self.seen), &self.machine)
    }

    /// Runs `script` once: what it printed, or the failure when the runner refused it or it did
    /// not end.
    fn ask(&self, step: &str, script: &str) -> Result<Printed, String> {
        let printed = osascript(script).map_err(|error| super::redact(&error, &self.machine))?;
        if !printed.ok && refused(&printed.stderr) {
            return Err(super::redact(&refusal(step, &printed), &self.machine));
        }
        Ok(printed)
    }

    /// Runs `script` once and requires that it succeed.
    fn read(&self, step: &str, script: &str, expected: &str) -> Result<Printed, String> {
        let printed = self.ask(step, script)?;
        if printed.ok {
            Ok(printed)
        } else {
            Err(self.fail(step, &printed.shown(), expected))
        }
    }

    /// Runs `script` until `done` accepts what it printed, at most `wait`, and fails early when
    /// the app ends. `done` answers `None` to wait on, or the verdict.
    fn wait_for(
        &self,
        app: &mut Running,
        step: &str,
        script: &str,
        expected: &str,
        wait: Duration,
        done: impl Fn(&str) -> Option<Result<(), String>>,
    ) -> Result<Printed, String> {
        let start = Instant::now();
        loop {
            if let Some(status) = app.ended() {
                return Err(self.fail(
                    step,
                    &format!("that the app ended ({status}) with {}", app.last_words()),
                    expected,
                ));
            }
            let printed = self.ask(step, script)?;
            if printed.ok {
                match done(&printed.stdout) {
                    Some(Ok(())) => return Ok(printed),
                    Some(Err(problem)) => {
                        return Err(self.fail(
                            step,
                            &format!("{} ({problem})", printed.shown()),
                            expected,
                        ));
                    }
                    None => {}
                }
            }
            if start.elapsed() >= wait {
                return Err(self.fail(
                    step,
                    &format!("{} after {} s", printed.shown(), wait.as_secs()),
                    expected,
                ));
            }
            std::thread::sleep(POLL);
        }
    }

    /// Waits until a script answers `wanted`.
    fn wait_bool(
        &self,
        app: &mut Running,
        step: &str,
        script: &str,
        wanted: bool,
        expected: &str,
    ) -> Result<(), String> {
        self.wait_for(app, step, script, expected, STATE_WAIT, |printed| {
            (parse(printed) == [Value::Bool(wanted)]).then_some(Ok(()))
        })
        .map(|_| ())
    }

    /// Brings the app to the front, then presses Command and `key`.
    fn press(&mut self, app: &mut Running, key: char) -> Result<(), String> {
        let pid = app.pid();
        let step = format!("Command-{}", key.to_ascii_uppercase());
        self.wait_bool(
            app,
            &format!("{step}: bring the app to the front"),
            &activate_script(pid),
            true,
            "`true`: the app frontmost",
        )?;
        let printed = self.read(
            &step,
            &command_key_script(pid, key),
            "`true`: the key pressed",
        )?;
        if parse(&printed.stdout) != [Value::Bool(true)] {
            return Err(self.fail(
                &step,
                &printed.shown(),
                "`true`: the app frontmost when the key was pressed",
            ));
        }
        Ok(())
    }

    /// Waits for the first window and checks it.
    fn window(&mut self, app: &mut Running) -> Result<(), String> {
        let printed = self.wait_for(
            app,
            "the window",
            &window_script(app.pid()),
            "one window, subrole AXStandardWindow, title FireCraft, with the buttons \
             AXCloseButton, AXMinimizeButton and AXZoomButton or AXFullScreenButton",
            WINDOW_WAIT,
            |printed| check_window(&parse(printed)),
        )?;
        self.note(format!(
            "window (count, subrole, title, buttons): {}",
            printed.stdout.trim()
        ));
        Ok(())
    }

    /// Waits for the app to end and requires exit status 0.
    fn ends(&mut self, app: &mut Running, step: &str) -> Result<(), String> {
        match app.wait_exit(EXIT_WAIT) {
            Some(status) if status.success() => {
                self.note(format!("{step}: the app ended ({status})"));
                Ok(())
            }
            Some(status) => Err(self.fail(
                step,
                &format!("that the app ended ({status}) with {}", app.last_words()),
                "exit status 0",
            )),
            None => Err(self.fail(
                step,
                &format!("that the app still ran after {} s", EXIT_WAIT.as_secs()),
                "that it ends with exit status 0",
            )),
        }
    }

    /// The whole sequence, on the app at `executable`.
    fn run(&mut self, executable: &Path, home: &Path, work: &Path) -> Result<(), String> {
        let mut app = Running::start(executable, home, work, 1)?;
        let pid = app.pid();
        self.window(&mut app)?;

        let bar = self.read(
            "the menu bar",
            &menu_bar_script(pid),
            "the items Apple, FireCraft",
        )?;
        check_menu_bar(&parse(&bar.stdout))
            .map_err(|expected| self.fail("the menu bar", &bar.shown(), &expected))?;
        self.note(format!("menu bar: {}", bar.stdout.trim()));
        let names = self.read(
            "the application menu",
            &app_menu_script(pid),
            "the names of its items",
        )?;
        let keys = self.read(
            "the application menu's keys",
            &app_menu_keys_script(pid),
            "the key of each item",
        )?;
        self.note(format!("application menu: {}", names.stdout.trim()));
        self.note(format!(
            "its keys (AXMenuItemCmdChar): {}",
            keys.stdout.trim()
        ));
        check_app_menu(&parse(&names.stdout), &parse(&keys.stdout)).map_err(|expected| {
            self.fail(
                "the application menu",
                &format!("{}; keys {}", names.shown(), keys.shown()),
                &expected,
            )
        })?;

        self.press(&mut app, 'm')?;
        self.wait_bool(
            &mut app,
            "Command-M",
            &minimized_script(pid),
            true,
            "`true`: AXMinimized of the window",
        )?;
        self.note(String::from("Command-M: AXMinimized true"));
        self.read(
            "restore the window",
            &restore_script(pid),
            "the window restored",
        )?;
        self.wait_bool(
            &mut app,
            "restore the window",
            &minimized_script(pid),
            false,
            "`false`: AXMinimized of the window",
        )?;
        self.note(String::from("restored: AXMinimized false"));
        // A window restored through the Accessibility interface was not shown to take the keys
        // again by itself, as one restored by a click in the Dock does (a key pressed right
        // after the restore reached nothing on the runner): raise it, as that click does, and
        // wait until it is the app's main window.
        self.read("raise the window", &raise_script(pid), "the window raised")?;
        match self.wait_bool(
            &mut app,
            "raise the window",
            &main_script(pid),
            true,
            "`true`: AXMain of the window",
        ) {
            Ok(()) => self.note(String::from("raised: AXMain true")),
            Err(problem) => self.defer(&problem),
        }

        self.press(&mut app, 'w')?;
        let closed = self.ends(&mut app, "Command-W");
        if let Err(problem) = &closed {
            self.defer(problem);
            // What the machine says about it, for the record; neither reading can fail the run.
            if let Ok(front) = self.ask("the frontmost process", &frontmost_id_script()) {
                self.note(format!(
                    "after the key, the frontmost process has unix id {} (the app has {pid})",
                    front.shown()
                ));
            }
            if let Ok(main) = self.ask("the main window", &main_script(pid)) {
                self.note(format!(
                    "after the key, AXMain of the window: {}",
                    main.shown()
                ));
            }
        }
        drop(app);
        if closed.is_err() {
            // Whether Command-W closes a window that was never in the Dock tells the key from
            // the restore.
            let mut fresh = Running::start(executable, home, work, 3)?;
            self.window(&mut fresh)?;
            self.press(&mut fresh, 'w')?;
            if let Err(problem) = self.ends(&mut fresh, "fresh start, Command-W") {
                self.defer(&problem);
            }
        }

        // Hiding is tried on a fresh start, so that the window's trip to the Dock and back
        // cannot be what kept the app visible.
        let mut again = Running::start(executable, home, work, 2)?;
        let pid = again.pid();
        self.window(&mut again)?;
        self.press(&mut again, 'h')?;
        let hidden = self.wait_bool(
            &mut again,
            "second start, Command-H",
            &visible_script(pid),
            false,
            "`false`: the app hidden",
        );
        match hidden {
            Ok(()) => self.note(String::from("second start, Command-H: visible false")),
            Err(problem) => {
                self.defer(&problem);
                // Whether the menu's own item hides the app tells a key that did not arrive
                // from an app that cannot be hidden on this machine.
                let hide = format!("Hide {PRODUCT}");
                let position = parse(&names.stdout)
                    .iter()
                    .position(|name| name.text() == Some(hide.as_str()))
                    .map(|at| at.saturating_add(1));
                // What the machine says about it, for the record; neither reading can fail the
                // run.
                if let Ok(front) = self.ask("the frontmost process", &frontmost_id_script()) {
                    self.note(format!(
                        "after the key, the frontmost process has unix id {} (the app has {pid})",
                        front.shown()
                    ));
                }
                if let Some(position) = position {
                    let step = "second start, the menu item Hide";
                    if let Ok(enabled) = self.ask(step, &item_enabled_script(pid, position)) {
                        self.note(format!("{step}: enabled {}", enabled.shown()));
                    }
                    self.read(step, &choose_item_script(pid, position), "the item chosen")?;
                    let by_item =
                        self.wait_bool(&mut again, step, &visible_script(pid), false, "hidden");
                    self.note(format!(
                        "{step}: {}",
                        if by_item.is_ok() {
                            "visible false: the menu item hides the app, the key did not"
                        } else {
                            "the app stayed visible: neither the key nor the item hides it here"
                        }
                    ));
                }
            }
        }
        self.read("show the app", &show_script(pid), "the app shown")?;
        self.wait_bool(
            &mut again,
            "show the app",
            &visible_script(pid),
            true,
            "`true`: the app shown",
        )?;
        self.window(&mut again)?;
        self.note(String::from("shown again: visible true, the window back"));

        // The menu's About item opens the system's About panel: an About screen, which must
        // carry the trademark notice (PRD-041). The panel shows the bundle's credits file.
        let step = "the About panel";
        let about = format!("About {PRODUCT}");
        let position = parse(&names.stdout)
            .iter()
            .position(|name| name.text() == Some(about.as_str()))
            .map(|at| at.saturating_add(1));
        let notice = macos::trademark_notice(&crate::repo::read(macos::README)?)?;
        match position {
            Some(position) => {
                self.read(step, &choose_item_script(pid, position), "the item chosen")?;
                let shown = self.wait_for(
                    &mut again,
                    step,
                    &window_texts_script(pid),
                    "the trademark notice among the texts of the app's windows",
                    STATE_WAIT,
                    |printed| holds_notice(printed, &notice).then_some(Ok(())),
                );
                match shown {
                    Ok(_) => self.note(format!("{step}: it shows the trademark notice")),
                    Err(problem) => self.defer(&problem),
                }
            }
            None => {
                let problem = self.fail(step, &names.shown(), &format!("the item {about}"));
                self.defer(&problem);
            }
        }

        self.press(&mut again, 'q')?;
        if let Err(problem) = self.ends(&mut again, "second start, Command-Q") {
            self.defer(&problem);
        }
        self.verdict()
    }
}

/// `package verify mac-app`.
pub fn verify(names: &Names) -> Result<(), String> {
    macos::only_on_macos("`cargo xtask package verify mac-app`")?;
    let work = super::fresh_work_dir("mac-app-test")?;
    let home = work.join("home");
    std::fs::create_dir_all(&home)
        .map_err(|error| format!("{STEP}: cannot create the app's home folder: {error}"))?;
    let mounted = macos::mount(names, &work, "verify mac-app: hdiutil attach")?;
    let executable = mounted
        .point
        .join(APP)
        .join("Contents")
        .join("MacOS")
        .join(EXECUTABLE);
    let mut probe = Probe::new();
    // The app is ended inside `run`, on every way out of it, before the image is detached.
    let result = probe.run(&executable, &home, &work);
    drop(mounted);
    result?;
    let record = format!(
        "{APP} from {}, read through System Events by the process's unix id:\n{}",
        names.dmg(),
        probe.seen.join("\n")
    );
    annotations::defer_notice("verify mac-app: what a Mac user sees", &record);
    println!(
        "{}: a standard window titled {PRODUCT} with its three buttons, the menu bar of the Apple \
         menu and {PRODUCT}, and Command-M, Command-H, Command-W and Command-Q do what a Mac user \
         expects",
        names.dmg()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Printed, Value, activate_script, app_menu_keys_script, app_menu_script, check_app_menu,
        check_menu_bar, check_window, choose_item_script, command_key_script, failure,
        frontmost_id_script, holds_notice, item_enabled_script, main_script, menu_bar_script,
        minimized_script, parse, raise_script, refusal, refused, restore_script, show_script,
        visible_script, window_script, window_texts_script,
    };
    use firecraft_testkit::covers;

    const OPEN: &str =
        "tell application \"System Events\"\n\tset p to first process whose unix id is 4242\n";

    #[test]
    fn each_script_names_the_process_by_its_unix_id_and_reads_one_thing() {
        covers!("UX-007");
        let cases = [
            (
                window_script(4242),
                "\tif (count of windows of p) is 0 then return {0}\n\tset w to window 1 of p\n\
                 \treturn {count of windows of p, subrole of w, name of w} & (subrole of every \
                 button of w)\nend tell",
            ),
            (
                menu_bar_script(4242),
                "\treturn name of every menu bar item of menu bar 1 of p\nend tell",
            ),
            (
                app_menu_script(4242),
                "\treturn name of every menu item of menu 1 of menu bar item 2 of menu bar 1 of \
                 p\nend tell",
            ),
            (
                app_menu_keys_script(4242),
                "\treturn value of attribute \"AXMenuItemCmdChar\" of every menu item of menu 1 \
                 of menu bar item 2 of menu bar 1 of p\nend tell",
            ),
            (
                activate_script(4242),
                "\tset frontmost of p to true\n\treturn frontmost of p\nend tell",
            ),
            (
                command_key_script(4242, 'm'),
                "\tif frontmost of p is false then return false\n\tkeystroke \"m\" using command \
                 down\n\treturn true\nend tell",
            ),
            (
                minimized_script(4242),
                "\treturn value of attribute \"AXMinimized\" of window 1 of p\nend tell",
            ),
            (
                restore_script(4242),
                "\tset value of attribute \"AXMinimized\" of window 1 of p to false\n\treturn \
                 value of attribute \"AXMinimized\" of window 1 of p\nend tell",
            ),
            (visible_script(4242), "\treturn visible of p\nend tell"),
            (
                raise_script(4242),
                "\tperform action \"AXRaise\" of window 1 of p\n\treturn true\nend tell",
            ),
            (
                main_script(4242),
                "\treturn value of attribute \"AXMain\" of window 1 of p\nend tell",
            ),
            (
                window_texts_script(4242),
                "\tset found to {}\n\trepeat with w in windows of p\n\t\ttry\n\t\t\tset found to \
                 found & (value of every static text of w)\n\t\tend try\n\t\ttry\n\t\t\tset found \
                 to found & (value of every text area of every scroll area of w)\n\t\tend \
                 try\n\tend repeat\n\treturn found\nend tell",
            ),
            (
                item_enabled_script(4242, 4),
                "\treturn enabled of menu item 4 of menu 1 of menu bar item 2 of menu bar 1 of \
                 p\nend tell",
            ),
            (
                choose_item_script(4242, 4),
                "\tclick menu item 4 of menu 1 of menu bar item 2 of menu bar 1 of p\n\treturn \
                 true\nend tell",
            ),
            (
                show_script(4242),
                "\tset visible of p to true\n\tset frontmost of p to true\n\treturn visible of \
                 p\nend tell",
            ),
        ];
        assert_eq!(
            frontmost_id_script(),
            "tell application \"System Events\"\n\treturn unix id of first process whose frontmost \
             is true\nend tell"
        );
        for (script, rest) in cases {
            assert_eq!(script, format!("{OPEN}{rest}"));
            // No process is ever named: only by its unix id.
            assert!(!script.contains("process \""), "{script}");
            assert!(!script.contains("FireCraft"), "{script}");
        }
    }

    #[test]
    fn what_osascript_prints_is_read_as_values() {
        covers!("UX-007");
        assert_eq!(
            parse("About FireCraft, missing value, Services, true, false\n"),
            [
                Value::Text(String::from("About FireCraft")),
                Value::Missing,
                Value::Text(String::from("Services")),
                Value::Bool(true),
                Value::Bool(false),
            ]
        );
        assert_eq!(parse("false\n"), [Value::Bool(false)]);
        assert_eq!(
            parse("Apple, FireCraft\r\n"),
            [
                Value::Text(String::from("Apple")),
                Value::Text(String::from("FireCraft"))
            ]
        );
        assert_eq!(parse("\n"), []);
        assert_eq!(parse(""), []);
    }

    fn values(text: &str) -> Vec<Value> {
        parse(text)
    }

    #[test]
    fn the_window_must_be_one_standard_window_titled_firecraft_with_its_three_buttons() {
        covers!("UX-007");
        assert_eq!(check_window(&values("0\n")), None);
        assert_eq!(check_window(&values("")), None);
        let good = "1, AXStandardWindow, FireCraft, AXCloseButton, AXFullScreenButton, \
                    AXMinimizeButton\n";
        assert_eq!(check_window(&values(good)), Some(Ok(())));
        let zoom = "1, AXStandardWindow, FireCraft, AXCloseButton, AXZoomButton, AXMinimizeButton";
        assert_eq!(check_window(&values(zoom)), Some(Ok(())));
        let floating = good.replace("AXStandardWindow", "AXFloatingWindow");
        assert_eq!(
            check_window(&values(&floating)),
            Some(Err(String::from("the subrole is not AXStandardWindow")))
        );
        let bad = "2, AXDialog, firecraft, AXCloseButton, missing value";
        assert_eq!(
            check_window(&values(bad)),
            Some(Err(String::from(
                "2 windows, not 1, the subrole is not AXStandardWindow, the title is not \
                 FireCraft, no button AXMinimizeButton, no button AXZoomButton or \
                 AXFullScreenButton"
            )))
        );
    }

    #[test]
    fn the_menu_bar_is_the_apple_menu_and_the_application_menu_named_firecraft() {
        covers!("UX-007");
        assert_eq!(check_menu_bar(&values("Apple, FireCraft\n")), Ok(()));
        for bad in [
            "Apple, firecraft",
            "Apple, FireCraft, Window",
            "FireCraft",
            "",
        ] {
            assert!(check_menu_bar(&values(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_application_menu_names_the_product_and_hide_and_quit_have_their_keys() {
        covers!("UX-007");
        let names = "About FireCraft, missing value, Services, Hide FireCraft, Hide Others, Show \
                     All, missing value, Quit FireCraft\n";
        let keys = ", missing value, , h, h, , missing value, q\n";
        assert_eq!(check_app_menu(&values(names), &values(keys)), Ok(()));
        // As the menu shows them, in capitals.
        let capitals = ", missing value, , H, H, , missing value, Q";
        assert_eq!(check_app_menu(&values(names), &values(capitals)), Ok(()));
        // The process name of a Cargo binary.
        let lower = names.replace("FireCraft", "firecraft");
        assert_eq!(
            check_app_menu(&values(&lower), &values(keys)),
            Err(String::from(
                "items that include, in order, About FireCraft, Hide FireCraft, Hide Others, Show \
                 All, Quit FireCraft"
            ))
        );
        // An item missing, or out of order.
        let no_hide = names.replace("Hide FireCraft, ", "");
        assert!(check_app_menu(&values(&no_hide), &values(keys)).is_err());
        let swapped = names.replace("Hide Others, Show All", "Show All, Hide Others");
        assert!(check_app_menu(&values(&swapped), &values(keys)).is_err());
        let no_quit_key = ", missing value, , h, h, , missing value, missing value";
        assert_eq!(
            check_app_menu(&values(names), &values(no_quit_key)),
            Err(String::from("Quit FireCraft with the key Q"))
        );
        assert!(check_app_menu(&values(names), &values("h, q")).is_err());
    }

    #[test]
    fn a_refused_ui_script_is_told_apart_from_a_wrong_app() {
        covers!("UX-007");
        for stderr in [
            "36:120: execution error: System Events got an error: osascript is not allowed \
             assistive access. (-1719)",
            "execution error: System Events got an error: osascript is not allowed assistive \
             access. (-25211)",
            "execution error: An error of type -10827 has occurred. (-10827)",
            "execution error: An error of type -25211 has occurred. (-25211)",
            "execution error: Not authorized to send Apple events to System Events. (-1743)",
            "execution error: System Events got an error: osascript is not allowed to send \
             keystrokes. (1002)",
        ] {
            assert!(refused(stderr), "{stderr}");
        }
        for stderr in [
            "execution error: System Events got an error: Can’t get window 1 of process 1 whose \
             unix id = 4242. Invalid index. (-1719)",
            "execution error: System Events got an error: Can’t get process 1 whose unix id = \
             4242. (-1728)",
            "",
        ] {
            assert!(!refused(stderr), "{stderr}");
        }
        let printed = Printed {
            ok: false,
            stdout: String::new(),
            stderr: String::from(
                "execution error: System Events got an error: osascript is not allowed assistive \
                 access. (-1719)\n",
            ),
        };
        assert_eq!(
            refusal("the window", &printed),
            "verify mac-app: the runner did not allow UI scripting (the window): osascript \
             printed error output `execution error: System Events got an error: osascript is \
             not allowed assistive access. (-1719)`. System Events needs the Accessibility \
             service and Apple events for /usr/bin/osascript on this runner; this says nothing \
             about the app"
        );
    }

    #[test]
    fn the_notice_is_found_among_the_texts_however_its_lines_are_broken() {
        covers!("PRD-041");
        let notice = "A is not affiliated with B. B's marks are trademarks of B.";
        assert!(holds_notice(
            "FireCraft, Version 0.0.1, A is not affiliated\nwith B.  B's marks are trademarks of B.\n",
            notice
        ));
        assert!(!holds_notice("FireCraft, Version 0.0.1, Copyright", notice));
        assert!(!holds_notice("A is not affiliated with B.", notice));
    }

    #[test]
    fn a_deferred_failure_fails_the_run_at_its_end_with_all_that_was_observed() {
        covers!("UX-007");
        let mut probe = super::Probe::new();
        probe.note(String::from("window: 1, AXStandardWindow"));
        assert_eq!(probe.verdict(), Ok(()), "nothing failed yet");
        let problem = probe.fail("Command-H", "`true` after 15 s", "`false`: the app hidden");
        probe.defer(&problem);
        probe.note(String::from("second start, Command-Q: the app ended"));
        assert_eq!(
            probe.verdict(),
            Err(String::from(
                "verify mac-app: 1 step(s) failed:\n  Command-H: read `true` after 15 s; expected \
                 `false`: the app hidden\nall that was observed:\n  window: 1, \
                 AXStandardWindow\n  FAILED: Command-H: read `true` after 15 s; expected `false`: \
                 the app hidden\n  second start, Command-Q: the app ended"
            ))
        );
    }

    #[test]
    fn a_failure_names_the_step_what_was_read_what_was_expected_and_what_came_before() {
        covers!("UX-007");
        let printed = Printed {
            ok: true,
            stdout: String::from("Apple, firecraft\n"),
            stderr: String::from("warning\n"),
        };
        assert_eq!(
            printed.shown(),
            "`Apple, firecraft`, error output `warning`"
        );
        assert_eq!(
            failure(
                "the menu bar",
                &printed.shown(),
                "the items Apple, FireCraft",
                &[String::from("window: 1, AXStandardWindow")]
            ),
            "verify mac-app: the menu bar: read `Apple, firecraft`, error output `warning`; \
             expected the items Apple, FireCraft\nobserved before:\n  window: 1, \
             AXStandardWindow"
        );
        assert_eq!(
            failure("the window", "nothing after 60 s", "one window", &[]),
            "verify mac-app: the window: read nothing after 60 s; expected one window"
        );
        let empty = Printed {
            ok: false,
            stdout: String::new(),
            stderr: String::new(),
        };
        assert_eq!(empty.shown(), "nothing");
    }
}
