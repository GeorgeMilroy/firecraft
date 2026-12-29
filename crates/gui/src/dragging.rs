//! Files dragged over the window from outside, for a host whose platform does not tell the toolkit
//! of them. The toolkit's platform for the browser keeps the browser from opening a dropped file
//! and says nothing of it, since a page has no paths; the page's own drag events name the files
//! by paths that the browser's file picker opens (CON-010), and here they become the events that
//! the desktop platforms send.

use std::path::PathBuf;

use gpui::{ExternalPaths, FileDropEvent, Pixels, Point};

/// What files dragged over the window do. Places are from the window's corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dragged {
    /// They are over it; may be said again and again.
    Over(Point<Pixels>),
    /// They left it, or the drag was given up.
    Left,
    /// They were dropped. Only now is it known which they are.
    Dropped {
        at: Point<Pixels>,
        paths: Vec<PathBuf>,
    },
}

/// The drag of files that is under way.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dragging {
    over: bool,
}

impl Dragging {
    /// The toolkit's events for what the files did, in the order in which they are to be
    /// dispatched.
    #[must_use]
    pub fn events(&mut self, dragged: Dragged) -> Vec<FileDropEvent> {
        let was_over = std::mem::take(&mut self.over);
        match dragged {
            Dragged::Over(position) => {
                self.over = true;
                vec![if was_over {
                    FileDropEvent::Pending { position }
                } else {
                    FileDropEvent::Entered {
                        position,
                        paths: ExternalPaths::default(),
                    }
                }]
            }
            Dragged::Left if was_over => vec![FileDropEvent::Exited],
            Dragged::Left => Vec::new(),
            Dragged::Dropped {
                at: position,
                paths,
            } => {
                // The toolkit keeps the paths a drag entered with, which were none: it ends, and
                // another one enters with those that are known now.
                let mut events = Vec::with_capacity(3);
                if was_over {
                    events.push(FileDropEvent::Exited);
                }
                events.push(FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths(paths.into()),
                });
                events.push(FileDropEvent::Submit { position });
                events
            }
        }
    }
}
