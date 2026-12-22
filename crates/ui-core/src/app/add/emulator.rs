//! What adding an emulator connection says: the services and their default addresses, and why an
//! address is refused (CON-031, CON-035).

use firecraft_engine::commands::connections::AddressCheck;
use firecraft_engine::connections::view::ServiceName;
use firecraft_i18n::tr;
use firecraft_model::Category;

use crate::app::emulators::service_name;
use crate::app::view;
use crate::wire;

/// The services, in the order the form lists them.
pub const SERVICES: [ServiceName; 4] = [
    ServiceName::Firestore,
    ServiceName::Authentication,
    ServiceName::RealtimeDatabase,
    ServiceName::CloudStorage,
];

/// Each service's default address on loopback (KC-017), in the order of [`SERVICES`].
pub const DEFAULTS: [&str; 4] = [
    "127.0.0.1:8080",
    "127.0.0.1:9099",
    "127.0.0.1:9000",
    "127.0.0.1:9199",
];

/// What Add connection starts with when a found emulator's **Add** was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefill {
    /// The services to use, each with its address as the form shows it.
    pub addresses: Vec<(ServiceName, String)>,
}

/// Why the web build reaches emulators on this computer only (CON-035, SEC-070).
pub fn web_hosts() -> String {
    tr!(
        "The web version reaches emulators on this computer only, at 127.0.0.1, [::1] or \
         localhost over http: its security policy is fixed when it is built, so it cannot reach \
         another host. The desktop app can."
    )
}

/// A service as the fact `service` of a refused address names it.
pub fn fact_service(fact: &str) -> String {
    let service = if fact == wire!("firestore") {
        ServiceName::Firestore
    } else if fact == wire!("authentication") {
        ServiceName::Authentication
    } else if fact == wire!("realtime_database") {
        ServiceName::RealtimeDatabase
    } else if fact == wire!("cloud_storage") {
        ServiceName::CloudStorage
    } else {
        return fact.to_owned();
    };
    service_name(service)
}

/// Why the engine refuses the address of `checked`, in words, or `None` when it reads it
/// (CON-031, CON-035, CON-122).
pub fn address_refusal(checked: &AddressCheck) -> Option<String> {
    let refused = checked.refused.as_ref()?;
    if refused.code == wire!("egress.emulator_hosts_fixed") {
        return Some(web_hosts());
    }
    let category = Category::ALL
        .into_iter()
        .find(|category| category.as_str() == refused.category)
        .unwrap_or(Category::InvalidInput);
    let reason = tr!(
        "The address of {service} cannot be used ({failure}). Write it as host:port, such as \
         127.0.0.1:8080, or as https://host:port for an emulator behind a TLS proxy.",
        service = service_name(checked.service),
        failure = tr!(
            "{problem}, code {code}",
            problem = view::category_name(category).to_lowercase(),
            code = refused.code
        )
    );
    Some(match refused.column {
        Some(column) => tr!(
            "{reason} The problem is at character {column}.",
            reason = reason,
            column = column
        ),
        None => reason,
    })
}
