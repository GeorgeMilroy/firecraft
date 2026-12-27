//! What a desktop host shows and asks for outside the interface itself: the window's name, its
//! sizes and its place, and the words of a Mac's application menu.

use firecraft_i18n::tr;

use crate::tokens::{breakpoint, desktop_window};

/// The smallest window, in points, at an interface scale of 100% (UX-042): the narrowest layout,
/// and as low as it still shows its bars and several rows.
pub const SMALLEST: [f32; 2] = [breakpoint::NARROWEST, breakpoint::SHORTEST];

/// The size of a new window, in points: the lower bound of the Expanded class wide, and low
/// enough for a small laptop.
pub const FIRST: [f32; 2] = [breakpoint::EXPANDED, breakpoint::MEDIUM];

/// The product's name, which is the window's title.
#[must_use]
pub fn name() -> String {
    tr!("FireCraft")
}

/// A rectangle in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Its left and its top edge.
    pub at: [f32; 2],
    /// Its width and its height.
    pub size: [f32; 2],
}

/// A screen that is there now.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// What the system calls it from one start to the next, when it has a name.
    pub name: Option<String>,
    /// The places a window can be given on it: without the system's own bars, and without what
    /// the system adds around the window.
    pub free: Frame,
}

impl Screen {
    /// The screen `name`, which has `visible` for windows, where the system adds `around` on each
    /// side of the place that a window is given.
    #[must_use]
    pub fn new(name: Option<String>, visible: Frame, around: [f32; 2]) -> Self {
        let ([x, y], [width, height], [beside, above]) = (visible.at, visible.size, around);
        Self {
            name,
            free: Frame {
                at: [x + beside, y + above],
                size: [
                    (width - beside - beside).max(0.0),
                    (height - above - above).max(0.0),
                ],
            },
        }
    }
}

/// What the system adds on each side of the place that a window is given: its title bar and its
/// borders on Windows. A Mac counts them as part of the window.
#[must_use]
pub const fn around(windows: bool) -> [f32; 2] {
    if windows {
        desktop_window::AROUND_ON_WINDOWS
    } else {
        [0.0; 2]
    }
}

/// Whether any of `window` lies on one of `screens`. One that is minimized does not on Windows,
/// which puts it far away from all of them and does not say of it then whether it was maximized.
#[must_use]
pub fn is_seen(window: Frame, screens: &[Frame]) -> bool {
    let [left, top] = window.at;
    let [width, height] = window.size;
    screens.iter().any(|screen| {
        let ([x, y], [wide, high]) = (screen.at, screen.size);
        left < x + wide && x < left + width && top < y + high && y < top + height
    })
}

/// Where the window was, as it is kept from one start to the next (UX-368).
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// The name of its screen.
    pub screen: Option<String>,
    /// The window when it is not maximized, from the corner of what its screen has for windows, so
    /// that it holds after the screens were arranged anew.
    pub frame: Frame,
    pub maximized: bool,
}

/// Where a window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Which of the screens.
    pub screen: usize,
    pub frame: Frame,
    pub maximized: bool,
}

/// Where the window opens on `screens`, of which `main` is the one for new windows: where it was
/// `kept`, or in the middle of the main screen when nothing is kept or its screen is gone.
/// It is never beyond the screen, which can have another scale or another size by now, and not
/// smaller than [`SMALLEST`]. None without a screen.
#[must_use]
pub fn place(kept: Option<&Kept>, screens: &[Screen], main: usize) -> Option<Placed> {
    // What was read back can hold any number.
    let kept = kept.filter(|kept| {
        let Frame { at, size } = kept.frame;
        at.into_iter().chain(size).all(f32::is_finite)
    });
    let same = kept
        .and_then(|kept| kept.screen.as_ref())
        .and_then(|name| screens.iter().position(|it| it.name.as_ref() == Some(name)));
    let at = same.unwrap_or(main);
    let free = screens.get(at)?.free;
    let wanted = kept.map_or(FIRST, |kept| kept.frame.size);
    let place = |axis: usize| {
        let [size, most, least] = [wanted, free.size, SMALLEST]
            .map(|size: [f32; 2]| size.get(axis).copied().unwrap_or_default());
        let size = size.min(most).max(least);
        let left = (most - size).max(0.0);
        let from = kept
            .filter(|_| same.is_some())
            .map_or(f32::midpoint(0.0, left), |kept| {
                kept.frame.at.get(axis).copied().unwrap_or_default()
            });
        let corner = free.at.get(axis).copied().unwrap_or_default();
        (corner + from.clamp(0.0, left), size)
    };
    let ((x, width), (y, height)) = (place(0), place(1));
    Some(Placed {
        screen: at,
        frame: Frame {
            at: [x, y],
            size: [width, height],
        },
        maximized: kept.is_some_and(|kept| kept.maximized),
    })
}

/// What is to be kept of a window that is at `frame` on `screen`.
#[must_use]
pub fn kept(frame: Frame, maximized: bool, screen: &Screen) -> Kept {
    let ([x, y], [left, top]) = (frame.at, screen.free.at);
    Kept {
        screen: screen.name.clone(),
        frame: Frame {
            at: [x - left, y - top],
            size: frame.size,
        },
        maximized,
    }
}

/// The items of the application menu that macOS shows (UX-007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuWord {
    About,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

impl MenuWord {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::About => tr!("About FireCraft"),
            Self::Hide => tr!("Hide FireCraft"),
            Self::HideOthers => tr!("Hide Others"),
            Self::ShowAll => tr!("Show All"),
            Self::Quit => tr!("Quit FireCraft"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FIRST, Frame, Kept, MenuWord, SMALLEST, Screen, around, is_seen, kept, name, place,
    };
    use firecraft_testkit::covers;

    fn frame(x: f32, y: f32, width: f32, height: f32) -> Frame {
        Frame {
            at: [x, y],
            size: [width, height],
        }
    }

    fn screen(name: &str, free: Frame) -> Screen {
        Screen {
            name: Some(name.to_owned()),
            free,
        }
    }

    /// The main screen, whose top 40 points are the system's, and one on its left.
    fn two() -> [Screen; 2] {
        [
            screen("main", frame(0.0, 40.0, 1_920.0, 1_040.0)),
            screen("left", frame(-2_560.0, 0.0, 2_560.0, 1_440.0)),
        ]
    }

    #[test]
    fn the_window_opens_where_it_was() {
        covers!("UX-367");
        let was = frame(-2_000.0, 300.0, 1_100.0, 700.0);
        for maximized in [false, true] {
            let kept = kept(was, maximized, &two()[1]);
            assert_eq!(kept.frame, frame(560.0, 300.0, 1_100.0, 700.0));
            let placed = place(Some(&kept), &two(), 0).unwrap();
            assert_eq!((placed.screen, placed.maximized), (1, maximized));
            assert_eq!(placed.frame, was);
            // The other screen is on the right by now, and is the main one.
            let moved = [
                screen("left", frame(1_920.0, 0.0, 2_560.0, 1_440.0)),
                two()[0].clone(),
            ];
            let placed = place(Some(&kept), &moved, 0).unwrap();
            assert_eq!(placed.screen, 0);
            assert_eq!(placed.frame, frame(2_480.0, 300.0, 1_100.0, 700.0));
        }
    }

    #[test]
    fn a_window_whose_screen_is_gone_opens_in_the_middle_of_the_main_one() {
        covers!("UX-367");
        let kept = kept(frame(-300.0, 1_300.0, 1_100.0, 700.0), true, &two()[1]);
        let left = &two()[..1];
        let placed = place(Some(&kept), left, 0).unwrap();
        assert_eq!((placed.screen, placed.maximized), (0, true));
        assert_eq!(placed.frame, frame(410.0, 210.0, 1_100.0, 700.0));
        // A screen without a name is not taken for it.
        let mut nameless = left.to_vec();
        nameless[0].name = None;
        let unnamed = Kept {
            screen: None,
            ..kept
        };
        assert_eq!(place(Some(&unnamed), &nameless, 0), Some(placed));
        assert_eq!(place(Some(&unnamed), &[], 0), None);
    }

    #[test]
    fn a_window_is_whole_on_a_screen_of_another_scale_or_size() {
        covers!("UX-367", "ARC-004");
        let was = kept(frame(800.0, 340.0, 1_100.0, 700.0), false, &two()[0]);
        // At twice the scale the same screen has half the points.
        let half = [screen("main", frame(0.0, 20.0, 960.0, 520.0))];
        let placed = place(Some(&was), &half, 0).unwrap();
        assert_eq!(placed.frame, frame(0.0, 20.0, 960.0, 520.0));
        // At a somewhat larger one it is moved as far as it has to be.
        let larger = [screen("main", frame(0.0, 30.0, 1_536.0, 834.0))];
        let placed = place(Some(&was), &larger, 0).unwrap();
        assert_eq!(placed.frame, frame(436.0, 164.0, 1_100.0, 700.0));
        // Whatever was read back, it is one that can be used.
        let numbers = [f32::NAN, f32::INFINITY, -1e30, -1.0, 0.0, 1.0, 1e30];
        for at in numbers {
            for size in numbers {
                let kept = Kept {
                    frame: frame(at, at, size, size),
                    ..was.clone()
                };
                let Frame {
                    at: [x, y],
                    size: [width, height],
                } = place(Some(&kept), &two(), 0).unwrap().frame;
                assert!(width >= SMALLEST[0] && height >= SMALLEST[1]);
                assert!(x >= 0.0 && x + width <= 1_920.0, "{at} {size}: {x} {width}");
                assert!(y >= 40.0 && y + height <= 1_080.0, "{at} {size}");
            }
        }
    }

    #[test]
    fn a_first_window_is_in_the_middle_of_the_main_screen_and_fits_on_it() {
        covers!("UX-367");
        let placed = place(None, &two(), 0).unwrap();
        assert_eq!((placed.frame.size, placed.maximized), (FIRST, false));
        let [x, y] = placed.frame.at;
        assert_eq!(
            [x * 2.0 + FIRST[0], (y - 40.0) * 2.0 + FIRST[1]],
            [1_920.0, 1_040.0]
        );
        let small = [screen("small", frame(0.0, 0.0, 800.0, 500.0))];
        let placed = place(None, &small, 0).unwrap();
        assert_eq!(placed.frame, frame(0.0, 0.0, 800.0, 500.0));
    }

    /// The title bar can be reached: what Windows adds around the window is on the screen too.
    #[test]
    fn the_title_bar_and_the_borders_are_on_the_screen() {
        covers!("UX-367");
        // 1366 by 768 at 125 %, with a taskbar of 48 points.
        let visible = frame(0.0, 0.0, 1_092.8, 566.4);
        let [beside, above] = around(true);
        let screens = [Screen::new(None, visible, around(true))];
        let was = Kept {
            screen: None,
            frame: frame(-50.0, -50.0, 3_000.0, 3_000.0),
            maximized: false,
        };
        for kept in [None, Some(&was)] {
            let Frame { at, size } = place(kept, &screens, 0).unwrap().frame;
            assert!(at[0] - beside >= 0.0 && at[1] - above >= 0.0, "{at:?}");
            assert!(
                at[0] + size[0] + beside <= 1_092.8 + 0.01,
                "{at:?} {size:?}"
            );
            assert!(at[1] + size[1] + above <= 566.4 + 0.01, "{at:?} {size:?}");
        }
        // Half of the 48 pixels that the title bar and the borders have at 125 %, in points.
        assert!(above >= 48.0 / 2.0 / 1.25);
        assert_eq!(around(false), [0.0, 0.0]);
        assert_eq!(Screen::new(None, visible, around(false)).free, visible);
    }

    #[test]
    fn a_window_that_was_put_away_is_on_no_screen() {
        covers!("UX-367");
        let screens = two().map(|screen| screen.free);
        assert!(is_seen(frame(100.0, 100.0, 800.0, 500.0), &screens));
        // Moved almost beyond an edge, and across two screens.
        assert!(is_seen(frame(1_900.0, 1_000.0, 800.0, 500.0), &screens));
        assert!(is_seen(frame(-400.0, 100.0, 800.0, 500.0), &screens));
        for scale in [1.0, 1.25, 2.0] {
            let away = -32_000.0 / scale;
            assert!(!is_seen(frame(away, away, 800.0, 500.0), &screens));
        }
        assert!(!is_seen(frame(0.0, 0.0, 800.0, 500.0), &[]));
    }

    #[test]
    fn the_window_has_the_products_name_and_the_menu_a_word_for_each_item() {
        covers!("UX-007");
        assert_eq!(name(), "FireCraft");
        let words = [
            MenuWord::About,
            MenuWord::Hide,
            MenuWord::HideOthers,
            MenuWord::ShowAll,
            MenuWord::Quit,
        ]
        .map(MenuWord::label);
        assert_eq!(
            words,
            [
                "About FireCraft",
                "Hide FireCraft",
                "Hide Others",
                "Show All",
                "Quit FireCraft"
            ]
        );
        // A new window is never smaller than the smallest.
        assert_eq!(SMALLEST, [360.0, 320.0]);
        const { assert!(FIRST[0] >= SMALLEST[0] && FIRST[1] >= SMALLEST[1]) };
    }
}
