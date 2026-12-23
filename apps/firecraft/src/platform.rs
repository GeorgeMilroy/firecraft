//! The toolkit over this system.

use firecraft_host::start::Failure;
use firecraft_model::text;
use gpui::{Application, AsyncApp};

/// The system gives no window.
pub const NO_WINDOW: Failure = Failure {
    cause: text!("window_system"),
    unavailable: true,
};

/// The toolkit, not yet running. On Windows it starts without graphics, which [`graphics`] then
/// asks for: a start that wants them at once ends in a panic where there are none.
///
/// # Errors
/// The system has nothing to show a window with.
#[cfg(windows)]
pub fn application() -> Result<Application, Failure> {
    let platform = gpui_platform_windows::WindowsPlatform::new(false).map_err(|_| NO_WINDOW)?;
    Ok(Application::with_platform(std::rc::Rc::new(platform))
        .with_windowing(gpui::WindowingRequest::Headless))
}

/// The toolkit, not yet running.
///
/// # Errors
/// None here; on Windows the toolkit can say that there is no window.
#[cfg(target_os = "macos")]
#[allow(clippy::unnecessary_wraps, reason = "the same shape as on Windows")]
pub fn application() -> Result<Application, Failure> {
    let platform = gpui_platform_macos::MacPlatform::new(false);
    Ok(Application::with_platform(std::rc::Rc::new(platform)))
}

/// Linux is a desktop platform from M11 (PRD-060); until then there is no window to show there.
///
/// # Errors
/// Always.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn application() -> Result<Application, Failure> {
    Err(NO_WINDOW)
}

/// Connects the running toolkit to the display and the graphics adapter, where that is not done
/// when it starts.
///
/// # Errors
/// There is no display to show a window on, or no adapter to draw it with.
#[cfg(windows)]
pub async fn graphics(cx: &AsyncApp) -> Result<(), Failure> {
    let environment = gpui::GraphicalEnvironment::detect();
    cx.update(|cx| cx.request_windowing(gpui::WindowingRequest::Windowed(environment)))
        .await
        .map_err(|_| Failure {
            cause: text!("graphics"),
            unavailable: true,
        })
}

/// See the function of the same name for Windows: here the toolkit is connected already.
///
/// # Errors
/// None.
#[cfg(not(windows))]
#[allow(clippy::unused_async, reason = "the same shape as on Windows")]
pub async fn graphics(_: &AsyncApp) -> Result<(), Failure> {
    Ok(())
}
