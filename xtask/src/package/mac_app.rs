//! `package verify mac-app` (UX-007): the desktop app, started from the mounted disk image, as a
//! Mac user meets it. It is driven only through `/usr/bin/osascript` and System Events, which
//! read and press what the user sees through the Accessibility interface, and it requires:
//!
//! 1. a window within 60 seconds: a standard window (`AXStandardWindow`) titled `FireCraft`, with
//!    the three native window buttons (close, minimize, and zoom or full screen);
//! 2. the menu bar of the Apple menu and the application menu, titled `FireCraft`, whose items
//!    include About, Hide, Hide Others, Show All and Quit, with the product's name where they
//!    carry one, and Command-H and Command-Q as the keys of Hide and Quit;
//! 3. Command-M minimizes the window, which is then restored as a user does, by opening the
//!    app's bundle again with `open`, and raised. When `open` cannot be shown to reach the
//!    running app alone (the processes of the bundle, read by unix id before and after, show a
//!    second instance), the window is restored through `AXMinimized` instead; the record says
//!    which way was taken. That instance is ended by the id read for it, each signal sent only
//!    while a reading made right before it still lists the id among the bundle's processes, and
//!    nothing sent when that reading fails; with `--on-this-machine` it is reported and never
//!    ended, since it may be a copy of the app that was started by hand;
//! 4. Command-W ends the app with exit status 0. On the first start, before any key, the
//!    window's `AXFocused` and `AXMain` are recorded as a baseline; before the key, the window's
//!    `AXFocused` and the title of the app's `AXFocusedWindow`. When the key does not end the
//!    app, the step fails, and for the diagnosis only, the window is given the focus through
//!    `AXFocused`, then clicked on its title bar, each followed by Command-W and a 10 s wait;
//!    the record says which of them ended the app. While it still runs, Command-H (which the
//!    application menu handles, not the window's content) is pressed and the app shown again,
//!    Command-comma (which opens the settings inside the window) is pressed with the number of
//!    the window's elements read before and after, and the window's close button is pressed
//!    through `AXPress`, with how the app ended. Then, besides a fresh start that is closed
//!    with Command-W, a start of its own is minimized with the window's minimize button instead
//!    of Command-M, restored and raised as before, and given Command-W, which tells whether the
//!    way into the Dock matters. Every wait of the diagnosis is bounded, most by 5 or 10 s;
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
//! read. A key, though, goes to whatever is frontmost when it is sent: the script presses it only
//! while the app is frontmost and reads the frontmost process right after, which the record
//! keeps with the step, but focus can still move in between. So the check runs by itself only on
//! a continuous-integration runner (`GITHUB_ACTIONS=true`), and elsewhere only when started with
//! `--on-this-machine`, on a machine left alone while it runs. Every wait is bounded. The app
//! runs with a private home folder for what it writes (its log goes under `$HOME/Library/Logs`),
//! and on every way out, failure, panic or timeout, it is ended through the handle of the process
//! this command started, then the image is detached.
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
/// Opens the app's bundle as the Dock and the Finder do.
const OPEN: &str = "/usr/bin/open";
/// Ends a second instance of the app, by its unix id.
const KILL: &str = "/bin/kill";
/// How long after `open` a second instance is looked for.
const REOPEN_SETTLE: Duration = Duration::from_secs(3);
/// How long the app may take to end after each Command-W of the diagnosis.
const DIAGNOSIS_WAIT: Duration = Duration::from_secs(10);
/// How long the diagnosis waits for a window or the app to change after a key or a button:
/// short, since the step has already failed and these waits only explain why.
const PROBE_WAIT: Duration = Duration::from_secs(5);
/// The signals that end a second instance, in order.
const SIGNALS: [&str; 2] = ["-TERM", "-KILL"];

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

/// Presses Command and `key`, only while the app is frontmost; answers `false` when it was not,
/// and otherwise the unix id of the process that is frontmost right after the key (`none` when
/// no process is). The key goes to whatever is frontmost when it is sent, so a change of focus
/// between the test and the key would send it to another program: reading the frontmost process
/// in the same script, right after, at least records such a stray key.
pub fn command_key_script(pid: u32, key: char) -> String {
    format!(
        "{}\tif frontmost of p is false then return false\n\tkeystroke \"{key}\" using command \
         down\n\ttry\n\t\treturn unix id of first process whose frontmost is true\n\ton error\n\t\t\
         return \"none\"\n\tend try\nend tell",
        opening(pid)
    )
}

/// What [`command_key_script`] answered: `None` when the app was not frontmost, so that no key
/// was pressed, or the unix id of the process that was frontmost right after the key, as printed
/// (`none` when there was none).
pub fn pressed(values: &[Value]) -> Option<String> {
    match values {
        [Value::Text(front)]
            if front == "none"
                || (!front.is_empty() && front.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(front.clone())
        }
        _ => None,
    }
}

/// Where the check may run: on a continuous-integration runner, or where whoever starts it says
/// that this machine may be used (`--on-this-machine`). It presses Command-M, Command-W, Command-H
/// and Command-Q (and, when Command-W fails, Command-comma), which go to whatever program is
/// frontmost at that moment; on a machine in use a change of focus would send them to another
/// program, which could close or quit it.
pub fn may_run_here(github_actions: Option<&str>, args: &[&str]) -> Result<(), String> {
    match args {
        [] if github_actions == Some("true") => Ok(()),
        ["--on-this-machine"] => Ok(()),
        [] => Err(format!(
            "{STEP}: this check presses Command-M, Command-W, Command-H and Command-Q, which go to \
             whatever program is frontmost at that moment, so on a machine in use a change of \
             focus could close or quit another program. It runs by itself only on a \
             continuous-integration runner (GITHUB_ACTIONS=true); to run it here, leave the \
             machine alone while it runs and pass --on-this-machine"
        )),
        _ => Err(String::from(
            "usage: cargo xtask package verify mac-app [--on-this-machine]",
        )),
    }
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

/// The bundle identifier of the app, as packaging/macos/Info.plist gives it.
pub const BUNDLE_ID: &str = "io.github.georgemilroy.firecraft";

/// The unix ids of every process of the app's bundle, read to tell whether `open` started a
/// second instance. Only ids are read, never a name.
pub fn bundle_ids_script() -> String {
    format!(
        "tell application \"System Events\"\n\treturn unix id of every process whose bundle \
         identifier is \"{BUNDLE_ID}\"\nend tell"
    )
}

/// Whether the first window has the keyboard focus (`AXFocused`).
pub fn focused_script(pid: u32) -> String {
    format!(
        "{}\treturn value of attribute \"AXFocused\" of window 1 of p\nend tell",
        opening(pid)
    )
}

/// The title of the window the app says has the keyboard focus (`AXFocusedWindow`), or `missing
/// value` when it names none.
pub fn focused_window_script(pid: u32) -> String {
    format!(
        "{}\ttry\n\t\treturn name of (value of attribute \"AXFocusedWindow\" of p)\n\ton \
         error\n\t\treturn missing value\n\tend try\nend tell",
        opening(pid)
    )
}

/// Gives the first window the keyboard focus and answers whether it has it.
pub fn focus_script(pid: u32) -> String {
    format!(
        "{}\tset value of attribute \"AXFocused\" of window 1 of p to true\n\treturn value of \
         attribute \"AXFocused\" of window 1 of p\nend tell",
        opening(pid)
    )
}

/// The first window's position and size, in screen points: x, y, width, height.
pub fn frame_script(pid: u32) -> String {
    format!(
        "{}\treturn (value of attribute \"AXPosition\" of window 1 of p) & (value of attribute \
         \"AXSize\" of window 1 of p)\nend tell",
        opening(pid)
    )
}

/// Presses, through the Accessibility interface (`AXPress`), the first window's button whose
/// subrole is `subrole`, such as `AXCloseButton` or `AXMinimizeButton`, as a click on it does;
/// answers `true` when the window has such a button, `false` when it has none. No key and no
/// mouse is used, so what the app does with it does not depend on which window has the keys.
pub fn press_button_script(pid: u32, subrole: &str) -> String {
    format!(
        "{}\tset w to window 1 of p\n\trepeat with b in every button of w\n\t\tif subrole of b is \
         \"{subrole}\" then\n\t\t\tperform action \"AXPress\" of b\n\t\t\treturn true\n\t\tend \
         if\n\tend repeat\n\treturn false\nend tell",
        opening(pid)
    )
}

/// The number of the app's windows and the number of the accessibility elements inside its
/// first window (`entire contents`), which a panel that opens in it raises.
pub fn element_count_script(pid: u32) -> String {
    format!(
        "{}\treturn {{count of windows of p, count of (entire contents of window 1 of p)}}\nend \
         tell",
        opening(pid)
    )
}

/// The two numbers [`element_count_script`] answered: the windows, then the elements of the
/// first; `None` when the answer is not two counts.
pub fn element_counts(values: &[Value]) -> Option<(u32, u32)> {
    match values {
        [Value::Text(windows), Value::Text(elements)] => {
            Some((windows.parse().ok()?, elements.parse().ok()?))
        }
        _ => None,
    }
}

/// How a note words the counts before and after a key: both numbers, and whether they changed.
pub fn counts_change(before: (u32, u32), after: (u32, u32)) -> String {
    let changed = if before == after {
        "unchanged"
    } else {
        "changed"
    };
    format!(
        "windows {} before the key and {} after, elements of the first window {} before and {} \
         after: {changed}",
        before.0, after.0, before.1, after.1
    )
}

/// A key as the record names it: the letter in capitals, or the name of a sign.
pub fn key_name(key: char) -> String {
    match key {
        ',' => String::from("comma"),
        other => other.to_ascii_uppercase().to_string(),
    }
}

/// What is done with a second instance of the app right before a signal would be sent to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Send this signal: the id is still a process of the bundle.
    Send(&'static str),
    /// The id is no longer a process of the bundle: it ended, and nothing is sent.
    Ended,
    /// The processes could not be read, so the id may now be another program's: nothing is sent.
    Unconfirmed,
    /// Reported and never ended: on a developer's machine, or the app's own id.
    Spared,
}

/// What is done with the second instance `id` right before `signal`: `current` is the bundle's
/// processes as read just before, `None` when they could not be read; `pid` is the app this
/// check started, which only its own handle ends; `on_this_machine` when the check runs on a
/// developer's machine, where another instance may be one its user started. A signal goes only
/// to an id read again as a process of the bundle right before it: a process id is reused once
/// its process has ended, so an id read earlier may by then name another program.
pub fn instance_ending(
    id: u32,
    pid: u32,
    signal: &'static str,
    current: Option<&[u32]>,
    on_this_machine: bool,
) -> Ending {
    if on_this_machine || id == pid {
        return Ending::Spared;
    }
    match current {
        None => Ending::Unconfirmed,
        Some(ids) if ids.contains(&id) => Ending::Send(signal),
        Some(_) => Ending::Ended,
    }
}

/// A click at a point of the screen, as a mouse makes it.
pub fn click_script(x: i64, y: i64) -> String {
    format!("tell application \"System Events\"\n\tclick at {{{x}, {y}}}\n\treturn true\nend tell")
}

/// The unix ids [`bundle_ids_script`] answered, or `None` when the answer is not a list of ids.
pub fn unix_ids(values: &[Value]) -> Option<Vec<u32>> {
    values
        .iter()
        .map(|value| value.text().and_then(|text| text.parse::<u32>().ok()))
        .collect()
}

/// The processes of the bundle that run after `open` and ran neither before it nor as the app
/// this check started: the instance `open` started, if it started one.
pub fn new_instances(before: &[u32], after: &[u32], pid: u32) -> Vec<u32> {
    after
        .iter()
        .copied()
        .filter(|id| *id != pid && !before.contains(id))
        .collect()
}

/// The height of a window's title bar, in points, as macOS draws a standard window's.
const TITLE_BAR: f64 = 28.0;

/// The middle of the title bar of a window whose frame [`frame_script`] answered, or `None` when
/// the answer is not four numbers or the window is too small to have one.
pub fn title_bar_point(values: &[Value]) -> Option<(i64, i64)> {
    let numbers: Vec<f64> = values
        .iter()
        .map(|value| value.text().and_then(|text| text.parse::<f64>().ok()))
        .collect::<Option<_>>()?;
    let [x, y, width, height] = numbers.as_slice() else {
        return None;
    };
    if *width < 2.0 || *height <= TITLE_BAR {
        return None;
    }
    let point = (x + width / 2.0, y + TITLE_BAR / 2.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "screen points, checked finite and far inside the range of i64"
    )]
    let rounded = |value: f64| value.round() as i64;
    (point.0.is_finite() && point.1.is_finite() && point.0.abs() < 1e9 && point.1.abs() < 1e9)
        .then(|| (rounded(point.0), rounded(point.1)))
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

/// The first line of a failure, as a note quotes it: the step, what was read and what was
/// expected, without what was observed before.
fn first_line(problem: &str) -> &str {
    problem.lines().next().unwrap_or(problem)
}

/// What is tried, in this order, after a Command-W that did not end the app.
#[derive(Clone, Copy)]
enum CloseTry {
    /// `AXFocused` of the window set to true.
    Focus,
    /// A click in the middle of the window's title bar.
    Click,
}

impl CloseTry {
    fn name(self) -> &'static str {
        match self {
            Self::Focus => "AXFocused of the window set to true",
            Self::Click => "a click on the window's title bar",
        }
    }
}

/// The record of what was read, and the paths of this machine to keep out of it.
struct Probe {
    seen: Vec<String>,
    /// The steps that failed without ending the run: the steps after them still say something.
    failed: Vec<String>,
    machine: Vec<(String, &'static str)>,
    /// Started with `--on-this-machine`: another instance of the app may be one its user
    /// started, so it is reported and never ended.
    on_this_machine: bool,
}

impl Probe {
    fn new(on_this_machine: bool) -> Self {
        Self {
            seen: Vec::new(),
            failed: Vec::new(),
            machine: super::machine_paths(),
            on_this_machine,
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
        self.wait_bool_within(app, step, script, wanted, expected, STATE_WAIT)
    }

    /// Waits at most `wait` until a script answers `wanted`.
    fn wait_bool_within(
        &self,
        app: &mut Running,
        step: &str,
        script: &str,
        wanted: bool,
        expected: &str,
        wait: Duration,
    ) -> Result<(), String> {
        self.wait_for(app, step, script, expected, wait, |printed| {
            (parse(printed) == [Value::Bool(wanted)]).then_some(Ok(()))
        })
        .map(|_| ())
    }

    /// Brings the app to the front, then presses Command and `key`.
    fn press(&mut self, app: &mut Running, key: char) -> Result<(), String> {
        let pid = app.pid();
        let step = format!("Command-{}", key_name(key));
        self.wait_bool(
            app,
            &format!("{step}: bring the app to the front"),
            &activate_script(pid),
            true,
            "`true`: the app frontmost",
        )?;
        let expected = "the unix id of the frontmost process after the key: the app frontmost \
                        when the key was pressed";
        let printed = self.read(&step, &command_key_script(pid, key), expected)?;
        let Some(front) = pressed(&parse(&printed.stdout)) else {
            return Err(self.fail(&step, &printed.shown(), expected));
        };
        // Recorded with the step, so that a key that reached another program shows in the
        // record. After Command-W, -H or -Q another process may rightly be in front.
        let whose = if front == pid.to_string() {
            "the app"
        } else {
            "not the app"
        };
        self.note(format!(
            "{step}: right after the key, the frontmost process has unix id {front}, {whose} \
             (the app has {pid})"
        ));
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

    /// The unix ids of the processes of the app's bundle, or `None` when they cannot be read.
    fn bundle_ids(&self, step: &str) -> Option<Vec<u32>> {
        let printed = self.ask(step, &bundle_ids_script()).ok()?;
        if printed.ok {
            unix_ids(&parse(&printed.stdout))
        } else {
            None
        }
    }

    /// Restores the minimized window as a user does: by opening the app's bundle again, as a
    /// click on its icon in the Dock or in the Finder does. When that cannot be shown to have
    /// reached the running app alone, the window is restored through the Accessibility
    /// interface instead, and the record says why.
    fn restore(&mut self, app: &mut Running, bundle: &Path) -> Result<(), String> {
        let pid = app.pid();
        let reopened = self.reopen(app, bundle);
        if !reopened {
            self.read(
                "restore the window",
                &restore_script(pid),
                "the window restored",
            )?;
        }
        self.wait_bool(
            app,
            "restore the window",
            &minimized_script(pid),
            false,
            "`false`: AXMinimized of the window",
        )?;
        let how = if reopened {
            "by opening the bundle"
        } else {
            "through AXMinimized"
        };
        self.note(format!("restored {how}: AXMinimized false"));
        Ok(())
    }

    /// Opens the bundle with `open` and answers whether the running app alone took it and
    /// showed its window again. A second instance that `open` started is ended by the unix id
    /// read for it, never by a name, so that the app under test is never touched.
    fn reopen(&mut self, app: &mut Running, bundle: &Path) -> bool {
        let pid = app.pid();
        // Without the ids from before, a second instance could not be told from the app.
        let Some(before) = self.bundle_ids("the app's processes before open") else {
            self.note(String::from(
                "restore: the app's processes could not be read before `open`; restored through \
                 AXMinimized",
            ));
            return false;
        };
        let mut command = Command::new(OPEN);
        process::remove_variables(&mut command);
        let opened = command
            .arg(bundle)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match opened {
            Ok(status) if status.success() => {}
            Ok(status) => {
                self.note(format!(
                    "restore: `open` of the bundle ended with {status}; restored through \
                     AXMinimized"
                ));
                return false;
            }
            Err(error) => {
                self.note(format!(
                    "restore: `open` could not start ({error}); restored through AXMinimized"
                ));
                return false;
            }
        }
        // A second instance may take a moment to show up as a process.
        let mut extra = Vec::new();
        let start = Instant::now();
        let mut read = false;
        while start.elapsed() < REOPEN_SETTLE {
            std::thread::sleep(POLL);
            if let Some(after) = self.bundle_ids("the app's processes after open") {
                read = true;
                extra = new_instances(&before, &after, pid);
                if !extra.is_empty() {
                    break;
                }
            }
        }
        if !extra.is_empty() {
            for id in &extra {
                self.end_instance(*id, pid);
            }
            self.note(format!(
                "restore: `open` started another instance (unix ids {extra:?}, the app has \
                 {pid}); restored through AXMinimized"
            ));
            return false;
        }
        if !read {
            self.note(String::from(
                "restore: the app's processes could not be read after `open`; restored through \
                 AXMinimized",
            ));
            return false;
        }
        self.note(format!(
            "restore: after `open` of the bundle, one process of the app runs (unix id {pid})"
        ));
        // `open` reached the app; whether it showed the window is what the wait tells.
        if let Err(problem) = self.wait_bool(
            app,
            "restore the window by opening the bundle",
            &minimized_script(pid),
            false,
            "`false`: AXMinimized of the window",
        ) {
            let line = problem.lines().next().unwrap_or(&problem).to_owned();
            self.note(format!(
                "restore: `open` did not show the window again ({line}); restored through \
                 AXMinimized"
            ));
            return false;
        }
        true
    }

    /// Ends a second instance of the app by the unix id read for it, and waits until it is gone
    /// so that the disk image can be detached. Before each signal the bundle's processes are
    /// read again, and the signal is sent only while the id is still one of them
    /// ([`instance_ending`]); on a developer's machine the instance is reported and left alone.
    fn end_instance(&mut self, id: u32, pid: u32) {
        let mut sent: Option<&str> = None;
        for signal in SIGNALS {
            let current = self.bundle_ids("the second instance");
            match instance_ending(id, pid, signal, current.as_deref(), self.on_this_machine) {
                Ending::Spared => {
                    self.note(format!(
                        "the second instance {id} was left running: with --on-this-machine it may \
                         be a copy of the app that was started by hand, which this check never \
                         ends; quit it to detach the disk image"
                    ));
                    return;
                }
                Ending::Ended => {
                    let after = sent.map_or_else(
                        || String::from("before any signal"),
                        |sent| format!("after {sent}"),
                    );
                    self.note(format!("the second instance {id} ended {after}"));
                    return;
                }
                Ending::Unconfirmed => {
                    self.note(format!(
                        "the second instance {id}: the app's processes could not be read before \
                         {signal}, so nothing was sent to an id that may no longer be the app's"
                    ));
                    return;
                }
                Ending::Send(to_send) => {
                    let mut command = Command::new(KILL);
                    process::remove_variables(&mut command);
                    let _ = command
                        .arg(to_send)
                        .arg(id.to_string())
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    sent = Some(to_send);
                }
            }
            let start = Instant::now();
            while start.elapsed() < EXIT_WAIT {
                if self
                    .bundle_ids("the second instance")
                    .is_some_and(|ids| !ids.contains(&id))
                {
                    self.note(format!("the second instance {id} ended after {signal}"));
                    return;
                }
                std::thread::sleep(POLL);
            }
        }
        self.note(format!("the second instance {id} still ran after -KILL"));
    }

    /// After a Command-W that did not end the app: tries what may give the window the keys,
    /// each followed by Command-W, and records which one ended the app. The step has failed
    /// already; these tries only say why.
    fn diagnose_close(&mut self, app: &mut Running) {
        let pid = app.pid();
        for attempt in [CloseTry::Focus, CloseTry::Click] {
            let name = attempt.name();
            let done = match attempt {
                CloseTry::Focus => self
                    .ask(name, &focus_script(pid))
                    .map(|printed| format!("it answered {}", printed.shown())),
                CloseTry::Click => match self.ask(name, &frame_script(pid)) {
                    Ok(frame) => match title_bar_point(&parse(&frame.stdout)) {
                        Some((x, y)) => self.ask(name, &click_script(x, y)).map(|printed| {
                            format!(
                                "the frame was {}, the click at {x}, {y} answered {}",
                                frame.shown(),
                                printed.shown()
                            )
                        }),
                        None => Err(format!("the frame {} names no title bar", frame.shown())),
                    },
                    Err(problem) => Err(problem),
                },
            };
            match done {
                Ok(what) => self.note(format!("diagnosis, {name}: {what}")),
                Err(problem) => {
                    let line = problem.lines().next().unwrap_or(&problem).to_owned();
                    self.note(format!("diagnosis, {name}: could not be done ({line})"));
                    continue;
                }
            }
            if let Err(problem) = self.press(app, 'w') {
                let line = problem.lines().next().unwrap_or(&problem).to_owned();
                self.note(format!("diagnosis, {name}, then Command-W: {line}"));
                return;
            }
            match app.wait_exit(DIAGNOSIS_WAIT) {
                Some(status) => {
                    self.note(format!(
                        "diagnosis: after {name}, Command-W ended the app ({status})"
                    ));
                    return;
                }
                None => self.note(format!(
                    "diagnosis: after {name}, the app still ran {} s after Command-W",
                    DIAGNOSIS_WAIT.as_secs()
                )),
            }
        }
    }

    /// The window's `AXFocused` and `AXMain` before any key, as a baseline that the restored
    /// window's are compared with. Neither reading can fail the run.
    fn baseline(&mut self, app: &Running, when: &str) {
        let pid = app.pid();
        let read = |probe: &Self, step: &str, script: &str| match probe.ask(step, script) {
            Ok(printed) => printed.shown(),
            Err(problem) => format!("unreadable ({})", first_line(&problem)),
        };
        let focused = read(self, "the window's focus", &focused_script(pid));
        let main = read(self, "the main window", &main_script(pid));
        self.note(format!(
            "{when}, before any key: AXFocused of the window {focused}, AXMain of the window \
             {main}"
        ));
    }

    /// Whether the app still runs; when it has ended, the record says so, and that the tries
    /// of `what` were not made.
    fn still_runs(&mut self, app: &mut Running, what: &str) -> bool {
        match app.ended() {
            None => true,
            Some(status) => {
                self.note(format!(
                    "after the failed Command-W, the app had ended ({status}): {what} not tried"
                ));
                false
            }
        }
    }

    /// The number of the app's windows and of the elements of its first window.
    fn counts(&self, pid: u32) -> Result<(u32, u32), String> {
        let printed = self
            .ask("the window's elements", &element_count_script(pid))
            .map_err(|problem| first_line(&problem).to_owned())?;
        if !printed.ok {
            return Err(printed.shown());
        }
        element_counts(&parse(&printed.stdout))
            .ok_or_else(|| format!("the answer {}", printed.shown()))
    }

    /// After a Command-W and the diagnosis tries that did not end the app, while it still runs:
    /// whether keys reach the app at all, and whether its window closes when no key asks it to.
    /// Command-H is handled by the application menu, not by the window's content; Command-comma
    /// opens the app's settings inside its window, which adds elements to it; the close button is
    /// pressed through the Accessibility interface, with no key. The step has failed already;
    /// nothing here can fail the run, and every wait is bounded.
    fn probe_after_failed_close(&mut self, app: &mut Running) {
        let pid = app.pid();
        let when = "after the failed Command-W";

        if !self.still_runs(app, "Command-H, Command-comma and the close button") {
            return;
        }
        match self.press(app, 'h') {
            Ok(()) => {
                let hidden = self.wait_bool_within(
                    app,
                    &format!("{when}, Command-H"),
                    &visible_script(pid),
                    false,
                    "`false`: the app hidden",
                    PROBE_WAIT,
                );
                match hidden {
                    Ok(()) => self.note(format!(
                        "{when}, Command-H: visible false, so the key reached the app's menu"
                    )),
                    Err(problem) => self.note(format!(
                        "{when}, Command-H: the app stayed visible ({})",
                        first_line(&problem)
                    )),
                }
            }
            Err(problem) => self.note(format!(
                "{when}, Command-H: not pressed ({})",
                first_line(&problem)
            )),
        }
        if !self.still_runs(app, "Command-comma and the close button") {
            return;
        }
        // Shown again as the second start does it, so that the next key has a window to reach.
        let shown = self
            .read("show the app", &show_script(pid), "the app shown")
            .and_then(|_| {
                self.wait_bool_within(
                    app,
                    "show the app",
                    &visible_script(pid),
                    true,
                    "`true`: the app shown",
                    PROBE_WAIT,
                )
            });
        match shown {
            Ok(()) => self.note(format!("{when}: shown again, visible true")),
            Err(problem) => self.note(format!(
                "{when}: not shown again ({})",
                first_line(&problem)
            )),
        }

        if !self.still_runs(app, "Command-comma and the close button") {
            return;
        }
        match self.counts(pid) {
            Err(problem) => self.note(format!(
                "{when}, Command-comma: the window's elements could not be counted before the \
                 key ({problem}), so the key was not pressed"
            )),
            Ok(before) => match self.press(app, ',') {
                Err(problem) => self.note(format!(
                    "{when}, Command-comma: not pressed ({})",
                    first_line(&problem)
                )),
                Ok(()) => {
                    // A moment for the settings to open: until the counts change, at most
                    // PROBE_WAIT.
                    let start = Instant::now();
                    let after = loop {
                        std::thread::sleep(POLL);
                        let now = self.counts(pid);
                        let changed = now.as_ref().is_ok_and(|now| *now != before);
                        if changed || start.elapsed() >= PROBE_WAIT || app.ended().is_some() {
                            break now;
                        }
                    };
                    match after {
                        Ok(after) => {
                            let limit = if after == before {
                                format!(" (read again for {} s)", PROBE_WAIT.as_secs())
                            } else {
                                String::new()
                            };
                            self.note(format!(
                                "{when}, Command-comma: {}{limit}",
                                counts_change(before, after)
                            ));
                        }
                        Err(problem) => self.note(format!(
                            "{when}, Command-comma: the window's elements could not be counted \
                             after the key ({problem})"
                        )),
                    }
                }
            },
        }

        if !self.still_runs(app, "the close button") {
            return;
        }
        let step = "AXPress on the window's AXCloseButton";
        match self.ask(step, &press_button_script(pid, "AXCloseButton")) {
            Ok(printed) => {
                let outcome = match app.wait_exit(DIAGNOSIS_WAIT) {
                    Some(status) => format!("the app ended ({status})"),
                    None => format!("the app still ran after {} s", DIAGNOSIS_WAIT.as_secs()),
                };
                self.note(format!(
                    "{when}, {step}: it answered {}; {outcome}",
                    printed.shown()
                ));
            }
            Err(problem) => self.note(format!(
                "{when}, {step}: could not be done ({})",
                first_line(&problem)
            )),
        }
    }

    /// In a start of its own: the window minimized with its own minimize button rather than
    /// with Command-M, restored by opening the bundle as before, raised, then Command-W. Whether
    /// the app ends tells whether the way into the Dock matters. Nothing here can fail the run,
    /// and the app is ended through its handle on the way out.
    fn probe_minimize_button(
        &mut self,
        executable: &Path,
        home: &Path,
        work: &Path,
        bundle: &Path,
    ) {
        let when = "start with the minimize button";
        let mut app = match Running::start(executable, home, work, 4) {
            Ok(app) => app,
            Err(problem) => {
                self.note(format!("{when}: not started ({})", first_line(&problem)));
                return;
            }
        };
        let pid = app.pid();
        if let Err(problem) = self.window(&mut app) {
            self.note(format!("{when}: no window ({})", first_line(&problem)));
            return;
        }
        let step = "AXPress on the window's AXMinimizeButton";
        match self.ask(step, &press_button_script(pid, "AXMinimizeButton")) {
            Ok(printed) => self.note(format!("{when}, {step}: it answered {}", printed.shown())),
            Err(problem) => {
                self.note(format!(
                    "{when}, {step}: could not be done ({})",
                    first_line(&problem)
                ));
                return;
            }
        }
        if let Err(problem) = self.wait_bool_within(
            &mut app,
            when,
            &minimized_script(pid),
            true,
            "`true`: AXMinimized of the window",
            PROBE_WAIT,
        ) {
            self.note(format!(
                "{when}: the window was not minimized ({})",
                first_line(&problem)
            ));
            return;
        }
        self.note(format!("{when}: AXMinimized true"));
        if let Err(problem) = self.restore(&mut app, bundle) {
            self.note(format!(
                "{when}: the window was not restored ({})",
                first_line(&problem)
            ));
            return;
        }
        // Raised as after Command-M, so that only the way into the Dock differs.
        let raised = self
            .read("raise the window", &raise_script(pid), "the window raised")
            .and_then(|_| {
                self.wait_bool_within(
                    &mut app,
                    "raise the window",
                    &main_script(pid),
                    true,
                    "`true`: AXMain of the window",
                    PROBE_WAIT,
                )
            });
        match raised {
            Ok(()) => self.note(format!("{when}: raised, AXMain true")),
            Err(problem) => self.note(format!("{when}: not raised ({})", first_line(&problem))),
        }
        if let Ok(focused) = self.ask("the window's focus", &focused_script(pid)) {
            self.note(format!(
                "{when}, before Command-W, AXFocused of the window: {}",
                focused.shown()
            ));
        }
        if let Err(problem) = self.press(&mut app, 'w') {
            self.note(format!(
                "{when}, Command-W: not pressed ({})",
                first_line(&problem)
            ));
            return;
        }
        match app.wait_exit(DIAGNOSIS_WAIT) {
            Some(status) => self.note(format!("{when}, Command-W: the app ended ({status})")),
            None => self.note(format!(
                "{when}, Command-W: the app still ran after {} s",
                DIAGNOSIS_WAIT.as_secs()
            )),
        }
    }

    /// The whole sequence, on the app at `executable`.
    fn run(&mut self, executable: &Path, home: &Path, work: &Path) -> Result<(), String> {
        let mut app = Running::start(executable, home, work, 1)?;
        let pid = app.pid();
        self.window(&mut app)?;
        self.baseline(&app, "first start");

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
        // The bundle is three folders above the executable: FireCraft.app/Contents/MacOS.
        let bundle = executable
            .ancestors()
            .nth(3)
            .ok_or_else(|| format!("{STEP}: the executable is not inside an app bundle"))?;
        self.restore(&mut app, bundle)?;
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

        // Whether the window has the keyboard focus when the key is pressed: a window that is
        // main but not key would let the key reach no window. Neither reading can fail the run.
        if let Ok(focused) = self.ask("the window's focus", &focused_script(pid)) {
            self.note(format!(
                "before Command-W, AXFocused of the window: {}",
                focused.shown()
            ));
        }
        if let Ok(window) = self.ask("the focused window", &focused_window_script(pid)) {
            self.note(format!(
                "before Command-W, the title of the app's AXFocusedWindow: {}",
                window.shown()
            ));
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
            self.diagnose_close(&mut app);
            // Whether keys reach the app at all, and whether the window closes without one.
            self.probe_after_failed_close(&mut app);
        }
        drop(app);
        if closed.is_err() {
            // Whether Command-W closes a window that was never in the Dock tells the key from
            // the restore.
            let mut fresh = Running::start(executable, home, work, 3)?;
            self.window(&mut fresh)?;
            self.baseline(&fresh, "fresh start");
            self.press(&mut fresh, 'w')?;
            if let Err(problem) = self.ends(&mut fresh, "fresh start, Command-W") {
                self.defer(&problem);
            }
            drop(fresh);
            // Whether the way into the Dock matters: the minimize button instead of the key.
            self.probe_minimize_button(executable, home, work, bundle);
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
pub fn verify(names: &Names, args: &[&str]) -> Result<(), String> {
    macos::only_on_macos("`cargo xtask package verify mac-app`")?;
    may_run_here(std::env::var("GITHUB_ACTIONS").ok().as_deref(), args)?;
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
    // On a developer's machine another instance of the app may be one its user started.
    let mut probe = Probe::new(args.contains(&"--on-this-machine"));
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
        BUNDLE_ID, Ending, bundle_ids_script, click_script, counts_change, element_count_script,
        element_counts, focus_script, focused_script, focused_window_script, frame_script,
        instance_ending, key_name, new_instances, press_button_script, title_bar_point, unix_ids,
    };
    use super::{
        Printed, Value, activate_script, app_menu_keys_script, app_menu_script, check_app_menu,
        check_menu_bar, check_window, choose_item_script, command_key_script, failure,
        frontmost_id_script, holds_notice, item_enabled_script, main_script, may_run_here,
        menu_bar_script, minimized_script, parse, pressed, raise_script, refusal, refused,
        restore_script, show_script, visible_script, window_script, window_texts_script,
    };
    use firecraft_testkit::covers;

    #[test]
    fn the_keys_are_pressed_only_on_a_runner_or_where_this_machine_is_offered() {
        covers!("UX-007");
        assert!(may_run_here(Some("true"), &[]).is_ok());
        assert!(may_run_here(None, &["--on-this-machine"]).is_ok());
        assert!(may_run_here(Some("true"), &["--on-this-machine"]).is_ok());
        for value in [None, Some(""), Some("false"), Some("1")] {
            let problem = may_run_here(value, &[]).unwrap_err();
            assert!(problem.contains("--on-this-machine"), "{problem}");
            assert!(
                problem.contains("whatever program is frontmost"),
                "{problem}"
            );
        }
        assert!(
            may_run_here(Some("true"), &["--anywhere"])
                .unwrap_err()
                .contains("usage")
        );
    }

    #[test]
    fn the_process_in_front_right_after_a_key_is_read_back() {
        covers!("UX-007");
        assert_eq!(pressed(&parse("4242\n")), Some(String::from("4242")));
        assert_eq!(pressed(&parse("none\n")), Some(String::from("none")));
        // Not frontmost, so nothing pressed; or an answer that is no unix id.
        assert_eq!(pressed(&parse("false\n")), None);
        assert_eq!(pressed(&parse("true\n")), None);
        assert_eq!(pressed(&parse("12, 13\n")), None);
        assert_eq!(pressed(&parse("")), None);
        assert_eq!(pressed(&parse("Finder\n")), None);
    }

    #[test]
    fn the_processes_of_the_bundle_are_read_by_id_and_a_second_instance_is_told_apart() {
        covers!("UX-007");
        // The id the check looks for is the one the bundle is built with.
        let plist = include_str!("../../../packaging/macos/Info.plist");
        assert!(
            plist.contains(&format!("<string>{BUNDLE_ID}</string>")),
            "{plist}"
        );
        assert_eq!(
            bundle_ids_script(),
            "tell application \"System Events\"\n\treturn unix id of every process whose bundle \
             identifier is \"io.github.georgemilroy.firecraft\"\nend tell"
        );
        assert_eq!(unix_ids(&parse("4242\n")), Some(vec![4242]));
        assert_eq!(unix_ids(&parse("4242, 4300\n")), Some(vec![4242, 4300]));
        // No process of the bundle prints nothing: an empty list, which is no failure to read.
        assert_eq!(unix_ids(&parse("")), Some(Vec::new()));
        for unreadable in [
            "missing value\n",
            "true\n",
            "FireCraft\n",
            "4242, x\n",
            "-1\n",
        ] {
            assert_eq!(unix_ids(&parse(unreadable)), None, "{unreadable}");
        }

        // The app alone, before and after: nothing to end.
        assert!(new_instances(&[4242], &[4242], 4242).is_empty());
        // `open` started one more; one that ran before is never counted as new.
        assert_eq!(
            new_instances(&[4242, 77], &[77, 4242, 5000], 4242),
            vec![5000]
        );
        // The app itself is never counted, even when it was missing from the first reading.
        assert_eq!(new_instances(&[], &[4242, 5000], 4242), vec![5000]);
        assert!(new_instances(&[4242], &[], 4242).is_empty());
    }

    #[test]
    fn the_window_s_focus_and_title_bar_are_read_for_the_diagnosis_of_command_w() {
        covers!("UX-007");
        for (script, rest) in [
            (
                focused_script(4242),
                "\treturn value of attribute \"AXFocused\" of window 1 of p\nend tell",
            ),
            (
                focused_window_script(4242),
                "\ttry\n\t\treturn name of (value of attribute \"AXFocusedWindow\" of p)\n\ton \
                 error\n\t\treturn missing value\n\tend try\nend tell",
            ),
            (
                focus_script(4242),
                "\tset value of attribute \"AXFocused\" of window 1 of p to true\n\treturn value \
                 of attribute \"AXFocused\" of window 1 of p\nend tell",
            ),
            (
                frame_script(4242),
                "\treturn (value of attribute \"AXPosition\" of window 1 of p) & (value of \
                 attribute \"AXSize\" of window 1 of p)\nend tell",
            ),
        ] {
            assert_eq!(script, format!("{OPEN}{rest}"));
        }
        assert_eq!(
            click_script(640, 39),
            "tell application \"System Events\"\n\tclick at {640, 39}\n\treturn true\nend tell"
        );

        // Position then size: the middle of the width, halfway down the title bar.
        assert_eq!(
            title_bar_point(&parse("100, 25, 1080, 720\n")),
            Some((640, 39))
        );
        assert_eq!(
            title_bar_point(&parse("-1280, 0, 800, 600\n")),
            Some((-880, 14))
        );
        assert_eq!(
            title_bar_point(&parse("10.5, 20.5, 101, 300\n")),
            Some((61, 35))
        );
        for unreadable in [
            "",
            "100, 25, 1080\n",
            "100, 25, 1080, 720, 1\n",
            "100, 25, wide, 720\n",
            "missing value\n",
            // Too small to have a title bar.
            "0, 0, 1080, 20\n",
            "0, 0, 1, 720\n",
            "NaN, 0, 1080, 720\n",
            "1e300, 0, 1080, 720\n",
        ] {
            assert_eq!(title_bar_point(&parse(unreadable)), None, "{unreadable}");
        }
    }

    #[test]
    fn a_second_instance_gets_a_signal_only_while_a_reading_right_before_still_lists_it() {
        covers!("UX-007");
        // On a runner: each signal goes to an id that the reading just before still lists.
        for signal in ["-TERM", "-KILL"] {
            assert_eq!(
                instance_ending(5000, 4242, signal, Some(&[4242, 5000]), false),
                Ending::Send(signal)
            );
        }
        // Gone from the reading: it ended, and nothing is sent to an id that may be reused.
        assert_eq!(
            instance_ending(5000, 4242, "-KILL", Some(&[4242]), false),
            Ending::Ended
        );
        assert_eq!(
            instance_ending(5000, 4242, "-TERM", Some(&[]), false),
            Ending::Ended
        );
        // The reading failed: no signal, -KILL least of all, to an id not confirmed.
        for signal in ["-TERM", "-KILL"] {
            assert_eq!(
                instance_ending(5000, 4242, signal, None, false),
                Ending::Unconfirmed
            );
        }
        // On a developer's machine another instance is reported and never ended, whatever the
        // reading; and the app's own id is never signalled through its number.
        for current in [Some(&[4242_u32, 5000][..]), Some(&[][..]), None] {
            assert_eq!(
                instance_ending(5000, 4242, "-TERM", current, true),
                Ending::Spared
            );
            assert_eq!(
                instance_ending(4242, 4242, "-KILL", current, false),
                Ending::Spared
            );
        }
        assert_eq!(super::SIGNALS, ["-TERM", "-KILL"]);
    }

    #[test]
    fn the_buttons_are_pressed_and_the_elements_counted_through_the_accessibility_interface() {
        covers!("UX-007");
        for (script, rest) in [
            (
                press_button_script(4242, "AXCloseButton"),
                "\tset w to window 1 of p\n\trepeat with b in every button of w\n\t\tif subrole \
                 of b is \"AXCloseButton\" then\n\t\t\tperform action \"AXPress\" of b\n\t\t\t\
                 return true\n\t\tend if\n\tend repeat\n\treturn false\nend tell",
            ),
            (
                press_button_script(4242, "AXMinimizeButton"),
                "\tset w to window 1 of p\n\trepeat with b in every button of w\n\t\tif subrole \
                 of b is \"AXMinimizeButton\" then\n\t\t\tperform action \"AXPress\" of b\n\t\t\t\
                 return true\n\t\tend if\n\tend repeat\n\treturn false\nend tell",
            ),
            (
                element_count_script(4242),
                "\treturn {count of windows of p, count of (entire contents of window 1 of \
                 p)}\nend tell",
            ),
            (
                command_key_script(4242, ','),
                "\tif frontmost of p is false then return false\n\tkeystroke \",\" using command \
                 down\n\ttry\n\t\treturn unix id of first process whose frontmost is true\n\ton \
                 error\n\t\treturn \"none\"\n\tend try\nend tell",
            ),
        ] {
            assert_eq!(script, format!("{OPEN}{rest}"));
            assert!(!script.contains("process \""), "{script}");
            // Every block that opens is closed, line by line as osascript reads them.
            let opened = script.lines().filter(|line| {
                let line = line.trim();
                line.starts_with("tell ")
                    || line.starts_with("repeat ")
                    || (line.starts_with("if ") && line.ends_with(" then"))
                    || line == "try"
            });
            let closed = script
                .lines()
                .filter(|line| line.trim().starts_with("end "));
            assert_eq!(opened.count(), closed.count(), "{script}");
        }

        // Windows, then the elements of the first.
        assert_eq!(element_counts(&parse("1, 57\n")), Some((1, 57)));
        for unreadable in [
            "",
            "1\n",
            "1, 57, 3\n",
            "1, many\n",
            "missing value, 3\n",
            "-1, 3\n",
        ] {
            assert_eq!(element_counts(&parse(unreadable)), None, "{unreadable}");
        }
        assert_eq!(
            counts_change((1, 57), (1, 112)),
            "windows 1 before the key and 1 after, elements of the first window 57 before and \
             112 after: changed"
        );
        assert_eq!(
            counts_change((1, 57), (2, 57)),
            "windows 1 before the key and 2 after, elements of the first window 57 before and 57 \
             after: changed"
        );
        assert_eq!(
            counts_change((1, 57), (1, 57)),
            "windows 1 before the key and 1 after, elements of the first window 57 before and 57 \
             after: unchanged"
        );
        // The keys as the record names them.
        assert_eq!(key_name('w'), "W");
        assert_eq!(key_name('h'), "H");
        assert_eq!(key_name(','), "comma");
    }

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
                 down\n\ttry\n\t\treturn unix id of first process whose frontmost is true\n\ton \
                 error\n\t\treturn \"none\"\n\tend try\nend tell",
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
        let mut probe = super::Probe::new(false);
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
