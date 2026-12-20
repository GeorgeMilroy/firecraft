//! The fixed test vector of LOC-065: every value the layout computes from the vector's inputs,
//! and the values built from the adapter's outputs once the adapter work fills them in.

use firecraft_ports::keys::{INDEX_LABEL, keyed_hash_input};
use firecraft_ports::{KeyFamily, KeyId};
use firecraft_testkit::covers;
use serde_json::Value;

use crate::layout::{OwnRecord, Pointer, associated_data, envelope, generation_prefix, hashed_key};

const VECTOR: &str = include_str!("../../tests/vectors/layout-v1.json");

fn vector() -> Value {
    serde_json::from_str(VECTOR).unwrap()
}

fn hex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2)
            && text
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn text<'a>(value: &'a Value, path: &str) -> &'a str {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{path} is text in the vector"))
}

fn number(value: &Value, path: &str) -> u32 {
    value
        .pointer(path)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or_else(|| panic!("{path} is a number in the vector"))
}

/// The inputs, as the layout takes them.
struct Inputs {
    family: &'static str,
    generation: u32,
    meta: u32,
    natural_key: Vec<u8>,
    schema_version: u32,
    pointer: Pointer,
    record_nonce: [u8; 12],
    pointer_nonce: [u8; 12],
}

fn inputs(vector: &Value) -> Inputs {
    // The port names families by static text; the vector's family is checked against it.
    let family = "connections";
    assert_eq!(text(vector, "/inputs/family"), family);
    assert_eq!(hex(text(vector, "/inputs/device_key")).len(), 32);
    let generation = number(vector, "/inputs/generation");
    Inputs {
        family,
        generation,
        meta: number(vector, "/inputs/meta_generation"),
        natural_key: text(vector, "/inputs/natural_key").as_bytes().to_vec(),
        schema_version: number(vector, "/inputs/schema_version"),
        pointer: Pointer {
            generation,
            schema_version: number(vector, "/inputs/schema_version"),
            count: u64::from(number(vector, "/inputs/pointer_count")),
        },
        record_nonce: hex(text(vector, "/inputs/record_nonce"))
            .try_into()
            .unwrap(),
        pointer_nonce: hex(text(vector, "/inputs/pointer_nonce"))
            .try_into()
            .unwrap(),
    }
}

#[test]
fn the_layout_values_of_the_vector_are_reproduced() {
    covers!("LOC-065", "LOC-019", "LOC-011", "LOC-063", "LOC-064");
    let vector = vector();
    let inputs = inputs(&vector);
    let family = KeyFamily::new(inputs.family);
    assert_eq!(
        KeyId::Family {
            family,
            generation: inputs.generation
        }
        .label(),
        text(&vector, "/layout/family_key_info")
    );
    assert_eq!(INDEX_LABEL, text(&vector, "/layout/index_key_info"));
    assert_eq!(
        KeyId::Meta {
            generation: inputs.meta
        }
        .label(),
        text(&vector, "/layout/meta_key_info")
    );
    assert_eq!(
        to_hex(&keyed_hash_input(family, &inputs.natural_key)),
        text(&vector, "/layout/hmac_input")
    );
    assert_eq!(
        generation_prefix(inputs.family, inputs.generation),
        text(&vector, "/layout/record_store_key_prefix")
    );
    let pointer_key = OwnRecord::Current(inputs.family.to_owned()).key(inputs.meta);
    assert_eq!(pointer_key, text(&vector, "/layout/pointer_store_key"));
    assert_eq!(
        to_hex(&associated_data("_meta", &pointer_key, 1)),
        text(&vector, "/layout/pointer_associated_data")
    );
    assert_eq!(
        to_hex(&inputs.pointer.encode()),
        text(&vector, "/layout/pointer_plaintext")
    );
    // The plaintext is JSON (LOC-068).
    serde_json::from_str::<Value>(text(&vector, "/inputs/record_plaintext")).unwrap();
}

/// The values built from the adapter's outputs, checked for every output already filled in.
#[test]
fn the_values_built_from_the_adapter_outputs_follow_the_layout() {
    covers!("LOC-065", "LOC-060", "LOC-063", "LOC-011");
    let vector = vector();
    let inputs = inputs(&vector);
    let adapter = |name: &str| {
        vector
            .pointer(&format!("/adapter/{name}"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if let Some(hash) = adapter("index_hash") {
        let hash: [u8; 32] = hex(&hash).try_into().unwrap();
        let store_key = hashed_key(inputs.family, inputs.generation, &hash);
        assert_eq!(
            adapter("record_store_key").as_deref(),
            Some(store_key.as_str())
        );
        let data = associated_data(inputs.family, &store_key, inputs.schema_version);
        assert_eq!(adapter("record_associated_data"), Some(to_hex(&data)));
    }
    if let Some(sealed) = adapter("record_sealed") {
        let sealed = hex(&sealed);
        let plaintext = text(&vector, "/inputs/record_plaintext");
        assert_eq!(sealed.len(), plaintext.len() + 16);
        assert_eq!(
            adapter("record_bytes"),
            Some(to_hex(&envelope(&inputs.record_nonce, &sealed)))
        );
    }
    if let Some(sealed) = adapter("pointer_sealed") {
        let sealed = hex(&sealed);
        assert_eq!(sealed.len(), 16 + 16);
        assert_eq!(
            adapter("pointer_bytes"),
            Some(to_hex(&envelope(&inputs.pointer_nonce, &sealed)))
        );
    }
}

/// The desktop adapter's tests (`firecraft-platform-native`, `vault::tests`) reproduce each of
/// these values from the device-bound key; this test keeps any of them from going missing.
#[test]
fn the_vector_holds_every_adapter_output() {
    covers!("LOC-065");
    let vector = vector();
    let adapter = vector
        .pointer("/adapter")
        .and_then(Value::as_object)
        .unwrap();
    let missing: Vec<&String> = adapter
        .iter()
        .filter(|(_, value)| value.is_null())
        .map(|(name, _)| name)
        .collect();
    assert!(missing.is_empty(), "the vector still lacks {missing:?}");
}
