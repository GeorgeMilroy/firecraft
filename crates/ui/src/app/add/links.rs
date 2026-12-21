//! Web addresses the interface shows and may open in the system browser (CON-100, CON-103,
//! SEC-032): always in full, as text that can be selected and copied, with a button that copies
//! it, and where the platform has an [`Opener`] a button that opens it.
//!
//! Only two kinds of address reach [`address`]: the ones FireCraft holds as constants
//! ([`web_page!`](crate::web_page)), and the enable link that the engine passes on in a remedy, which it
//! has already checked against the one form CON-103 allows. Nothing typed or read from a file is
//! ever opened.

use std::sync::Arc;

use egui::{RichText, Ui};
use firecraft_i18n::tr;
use firecraft_ports::{Opener, Spawner, Url};

use crate::components::Button;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::Palette;
use crate::tokens::contrast::Ink;
use crate::web_page;

/// The console page where service accounts and their keys are created (CON-100). Google's own
/// pages give this address; whether a `project` parameter selects the project the user named is
/// not settled (KC-184), so none is added and the console asks for the project itself.
pub(crate) const SERVICE_ACCOUNTS_PAGE: &str =
    web_page!("https://console.cloud.google.com/iam-admin/serviceaccounts");

/// What opening an address needs: the platform's opener, where there is one, and the spawner
/// that waits for it off the interface thread (ARC-040).
#[derive(Clone)]
pub(crate) struct Links {
    pub opener: Option<Arc<dyn Opener>>,
    pub spawner: Arc<dyn Spawner>,
}

/// Shows `page` in full, as text that can be selected and copied, with **Copy the address** and,
/// where the platform can open it, **Open in your browser**. `ink` is the text's color on what
/// it is drawn on.
pub(crate) fn address(ui: &mut Ui, links: &Links, page: &str, ink: Ink) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new(page)
                    .text_style(Type::Mono.style())
                    .color(ink.color(&palette)),
            )
            .selectable(true),
        );
        if Button::quiet(tr!("Copy the address"))
            .icon(Icon::Copy)
            .show(ui)
            .clicked()
        {
            ui.ctx().copy_text(page.to_owned());
        }
        if let Some(opener) = &links.opener {
            let open = Button::quiet(tr!("Open in your browser"))
                .icon(Icon::ExternalLink)
                .show(ui);
            crate::a11y::describe(&open, page);
            if open.clicked() {
                open_page(opener, &links.spawner, page);
            }
        }
    });
}

/// Opens `page` through the opener, on the spawner. The address stays shown beside the button,
/// so that a failure to open it leaves the user the address to copy.
fn open_page(opener: &Arc<dyn Opener>, spawner: &Arc<dyn Spawner>, page: &str) {
    let Ok(url) = Url::parse(page) else {
        return;
    };
    let opener = Arc::clone(opener);
    let _ = spawner.spawn(Box::pin(async move {
        let _ = opener.open_url(&url).await;
    }));
}
