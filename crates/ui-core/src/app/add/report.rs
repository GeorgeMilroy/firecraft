//! What a connection test found, in words (CON-002, CON-103).

use firecraft_engine::connections::view::{Outcome, ServiceReport};
use firecraft_i18n::tr;

use crate::status::Status;

/// What a probe found, in a word or two, and how serious it is.
pub fn outcome(service: &ServiceReport) -> (Status, String) {
    match service.outcome {
        Outcome::Reachable => (Status::Success, tr!("Reachable")),
        Outcome::ListingWorksDataUnknown => (Status::Info, tr!("Listing works")),
        Outcome::Refused => (Status::Danger, tr!("Refused")),
        Outcome::NotGranted => (Status::Info, tr!("Not granted")),
        Outcome::Failed => (Status::Warning, tr!("Failed")),
    }
}

/// The category of a service's error, in words.
pub fn category(service: &ServiceReport) -> String {
    service
        .category
        .map(|category| {
            firecraft_model::Category::ALL
                .into_iter()
                .find(|known| known.as_str() == category)
                .map_or_else(|| category.to_owned(), crate::app::view::category_name)
                .to_lowercase()
        })
        .unwrap_or_default()
}
