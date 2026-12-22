//! Draws the privacy statement (SEC-093), whose text is [`firecraft_ui_core::app::privacy`]'s.
//! Settings, Privacy and first run ([`super::first_run`]) show it in short, with the whole of it
//! a press away.

use egui::accesskit::Role;
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, UiBuilder};
use firecraft_i18n::tr;

use crate::components::feedback;
use crate::fonts::{self, Type};
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, space, stroke};

pub use firecraft_ui_core::app::privacy::*;

/// The colors of the statement, on the surface of a card (UX-064).
pub const INKS: &[Ink] = &[HEADING, BODY, HOST, KEY];

/// A heading of the statement.
pub const HEADING: Ink = Ink::text(Token::Text, &[Token::Surface]);

/// A paragraph, an item of a list, and what a host row says.
pub const BODY: Ink = Ink::text(Token::Text, &[Token::Surface]);

/// The hosts of a row of the table.
pub const HOST: Ink = Ink::text(Token::Text, &[Token::Surface]);

/// The names of a host row's columns: what is sent, and when.
pub const KEY: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);

/// Draws the whole statement, laid out for reading at any width: headings, paragraphs, and the
/// table of hosts as one block a row, with what is sent and when under the hosts. Every text
/// can be selected and copied.
pub fn whole(ui: &mut Ui) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    for block in statement() {
        match block {
            Block::Heading(text) => {
                ui.add_space(space::M);
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .text_style(Type::Heading.style())
                            .color(HEADING.color(&palette)),
                    )
                    .wrap(),
                );
                ui.add_space(space::XS);
            }
            Block::Paragraph(text) => {
                text_block(ui, &text, &palette);
                ui.add_space(space::S);
            }
            Block::Item(text) => {
                ui.horizontal_top(|ui| {
                    ui.add(
                        egui::Label::new(Type::Body.wrapped(tr!("•")).color(BODY.color(&palette)))
                            .selectable(false),
                    );
                    text_block(ui, &text, &palette);
                });
                ui.add_space(space::XS);
            }
            Block::Host(row) => {
                host_row(ui, &row, &palette);
                ui.add_space(space::S);
            }
        }
    }
}

/// A selectable, wrapping text of the statement.
pub fn text_block(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.add(
        egui::Label::new(Type::Body.wrapped(text).color(BODY.color(palette)))
            .selectable(true)
            .wrap(),
    );
}

/// One row of the table of hosts: a bordered group named by its hosts.
pub fn host_row(ui: &mut Ui, row: &HostRow, palette: &Palette) {
    let builder = UiBuilder::new()
        .accessibility_role(Role::Group)
        .accessibility_label(row.hosts.as_str());
    let _ = ui.scope_builder(builder, |ui| {
        Frame::new()
            .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(radius::CONTROL))
            .inner_margin(Margin::same(tokens::margin(space::M)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(row.hosts.as_str())
                            .text_style(Type::Mono.style())
                            .color(HOST.color(palette)),
                    )
                    .selectable(true)
                    .wrap(),
                );
                ui.add_space(space::XS);
                for (key, value) in [(tr!("What is sent"), &row.sent), (tr!("When"), &row.when)] {
                    ui.add(
                        egui::Label::new(
                            Type::Small
                                .wrapped(key)
                                .family(fonts::bold())
                                .color(KEY.color(palette)),
                        )
                        .selectable(false),
                    );
                    text_block(ui, value, palette);
                    ui.add_space(space::XS);
                }
            });
    });
}

/// Settings, Privacy: the sentence that says no privacy setting exists yet, the statement in
/// short, and the whole statement under a disclosure. Closed at first, as About's list of
/// libraries is, so that the sections after it stay a short scroll away on a narrow window.
pub fn show(ui: &mut Ui, no_settings: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.add(egui::Label::new(Type::Body.wrapped(no_settings).color(KEY.color(&palette))).wrap());
    ui.add_space(space::S);
    for sentence in short_statement()
        .into_iter()
        .chain([release_check_sentence()])
    {
        text_block(ui, &sentence, &palette);
        ui.add_space(space::XS);
    }
    egui::CollapsingHeader::new(tr!("Read the whole privacy statement"))
        .id_salt(ident!("privacy-statement"))
        .icon(feedback::disclosure_icon)
        .show(ui, whole);
}
