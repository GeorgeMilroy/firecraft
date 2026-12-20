//! The desktop `Opener`: hands an `http` or `https` address to the system's own way of opening
//! one in the default browser (SEC-011, SEC-032).
//!
//! - **Windows**: `Windows.System.Launcher.LaunchUriAsync`, the Windows Runtime interface for
//!   opening an address with the program the user chose for its scheme, given a `Uri` made from
//!   the address. No program is started by FireCraft and no command line is built. The call is
//!   waited for on a thread of the runtime's pool, and its answer, whether the address was handed
//!   over, is the result.
//! - **macOS**: `/usr/bin/open` with the address as its one argument.
//! - **Linux**: `/usr/bin/xdg-open` with the address as its one argument.
//!
//! On macOS and Linux the program is started by its absolute path, never through a shell, with
//! standard input, output and error connected to the null device. It is waited for on a thread of
//! its own, so that it is reaped whatever it does; the open counts as done once it started
//! (`xdg-open` may stay until the browser it started ends).
//!
//! Every other scheme is refused before anything is run. Which step is taken for an address is a
//! pure function, [`plan_for`], which the tests check for each system without running anything.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::Url;
use firecraft_ports::{BoxFuture, Opener};

use crate::DesktopSystem;

/// The program that opens an address on macOS.
pub const MACOS_OPEN: &str = "/usr/bin/open";
/// The program that opens an address on Linux.
pub const LINUX_OPEN: &str = "/usr/bin/xdg-open";

/// What opening an address runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// `Windows.System.Launcher.LaunchUriAsync` with this address.
    Launcher {
        /// The address, as the `Uri` is made from it.
        address: String,
    },
    /// This program, by its absolute path, with this one argument.
    Program {
        /// The program's absolute path.
        program: &'static str,
        /// The address.
        argument: String,
    },
}

/// What opening `url` on `system` runs.
///
/// # Errors
///
/// `InvalidInput` with code `opener.scheme_refused` for a scheme other than `http` and `https`
/// (SEC-032), and `opener.not_an_address` for an address that could be read as an option of the
/// program (one that starts with `-`, which a parsed URL never does).
pub fn plan_for(system: DesktopSystem, url: &Url) -> Result<Plan, Error> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::new(
            Category::InvalidInput,
            error_code!("opener.scheme_refused"),
        ));
    }
    let address = url.as_str().to_owned();
    if address.starts_with('-') {
        return Err(Error::new(
            Category::InvalidInput,
            error_code!("opener.not_an_address"),
        ));
    }
    Ok(match system {
        DesktopSystem::Windows => Plan::Launcher { address },
        DesktopSystem::MacOs => Plan::Program {
            program: MACOS_OPEN,
            argument: address,
        },
        DesktopSystem::Linux => Plan::Program {
            program: LINUX_OPEN,
            argument: address,
        },
    })
}

/// Carries out a plan.
type Launch = fn(Plan) -> BoxFuture<'static, Result<(), Error>>;

/// The desktop [`Opener`].
#[derive(Clone, Copy, Debug)]
pub struct NativeOpener {
    system: DesktopSystem,
    launch: Launch,
}

impl NativeOpener {
    /// The opener of the system this build runs on.
    #[must_use]
    pub fn new() -> Self {
        Self {
            system: DesktopSystem::CURRENT,
            launch,
        }
    }

    /// An opener that hands each plan to `launch` instead of carrying it out, so that a test sees
    /// what would be run and nothing is opened.
    #[cfg(test)]
    pub(crate) const fn recording(system: DesktopSystem, launch: Launch) -> Self {
        Self { system, launch }
    }
}

impl Default for NativeOpener {
    fn default() -> Self {
        Self::new()
    }
}

impl Opener for NativeOpener {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let plan = plan_for(self.system, url);
        let launch = self.launch;
        Box::pin(async move { launch(plan?).await })
    }
}

fn not_opened() -> Error {
    Error::new(Category::Unsupported, error_code!("opener.not_opened"))
}

/// Carries out `plan` on this system. A plan for another system is not carried out.
fn launch(plan: Plan) -> BoxFuture<'static, Result<(), Error>> {
    Box::pin(async move {
        match plan {
            Plan::Launcher { address } => launch_uri(address).await,
            Plan::Program { program, argument } => start(program, argument),
        }
    })
}

#[cfg(target_os = "windows")]
async fn launch_uri(address: String) -> Result<(), Error> {
    use windows::Foundation::Uri;
    use windows::System::Launcher;
    use windows::core::HSTRING;

    let launched = tokio::task::spawn_blocking(move || {
        let uri = Uri::CreateUri(&HSTRING::from(address.as_str()))?;
        Launcher::LaunchUriAsync(&uri)?.join()
    })
    .await
    .map_err(|_| not_opened())?
    .map_err(|_| not_opened())?;
    if launched { Ok(()) } else { Err(not_opened()) }
}

#[cfg(not(target_os = "windows"))]
async fn launch_uri(_address: String) -> Result<(), Error> {
    Err(not_opened())
}

#[cfg(not(target_os = "windows"))]
fn start(program: &'static str, argument: String) -> Result<(), Error> {
    use std::process::{Command, Stdio};

    let expected = if cfg!(target_os = "macos") {
        MACOS_OPEN
    } else {
        LINUX_OPEN
    };
    if program != expected {
        return Err(not_opened());
    }
    let mut child = Command::new(program)
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| not_opened())?;
    std::thread::Builder::new()
        .name(String::from("opener-wait"))
        .spawn(move || {
            let _ = child.wait();
        })
        .map(|_| ())
        .map_err(|_| not_opened())
}

#[cfg(target_os = "windows")]
fn start(_program: &'static str, _argument: String) -> Result<(), Error> {
    Err(not_opened())
}

#[cfg(test)]
mod tests;
