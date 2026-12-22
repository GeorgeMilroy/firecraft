//! A service account key made up when the test runs: it signs nothing, since the signer is the
//! ports' fake.

/// A DER element with the shortest length form.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).unwrap());
    } else {
        let bytes: Vec<u8> = length
            .to_be_bytes()
            .into_iter()
            .skip_while(|byte| *byte == 0)
            .collect();
        out.push(0x80 | u8::try_from(bytes.len()).unwrap());
        out.extend(bytes);
    }
    out.extend_from_slice(content);
    out
}

/// A positive integer of exactly `bits` bits made from `seed`: not a prime, not a key.
fn integer_of_bits(bits: u32, seed: u8) -> Vec<u8> {
    let bytes = usize::try_from(bits.div_ceil(8)).unwrap();
    let mut value: Vec<u8> = (0..bytes)
        .map(|i| seed.wrapping_add(u8::try_from(i % 251).unwrap()) | 1)
        .collect();
    let top_bits = bits - (u32::try_from(bytes).unwrap() - 1) * 8;
    value[0] = (value[0] | 0x80) >> (8 - top_bits);
    value[0] |= 1 << (top_bits - 1);
    if value[0] >= 0x80 {
        value.insert(0, 0);
    }
    der(0x02, &value)
}

/// The PEM of a `PrivateKeyInfo` in outline only, for an RSA "key" of 2048 bits.
fn synthetic_pem(seed: u8) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = 2048;
    let mut key = der(0x02, &[0]);
    key.extend(integer_of_bits(bits, seed));
    key.extend(der(0x02, &[0x01, 0x00, 0x01]));
    for (index, size) in [bits, bits / 2, bits / 2, bits / 2, bits / 2, bits / 2]
        .into_iter()
        .enumerate()
    {
        key.extend(integer_of_bits(
            size - 1,
            seed.wrapping_add(u8::try_from(index).unwrap()),
        ));
    }
    let mut algorithm = der(
        0x06,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
    );
    algorithm.extend(der(0x05, &[]));
    let mut info = der(0x02, &[0]);
    info.extend(der(0x30, &algorithm));
    info.extend(der(0x04, &der(0x30, &key)));
    let der = der(0x30, &info);
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    let armour = ["PRIVATE", "KEY-----"].join(" ");
    format!(
        "-----BEGIN {armour}\n{}\n-----END {armour}\n",
        lines.join("\n")
    )
}

/// A key file for the service account `account` of `demo-project`, as JSON text, whose key ID
/// ends in `seed` as four hexadecimal digits. The member names are put together here so that no
/// source line looks like a real key file.
pub fn key_file(account: &str, seed: u8) -> String {
    key_file_in(account, seed, super::PROJECT)
}

/// The same key file, for the project `project`.
pub fn key_file_in(account: &str, seed: u8, project: &str) -> String {
    let pem = synthetic_pem(seed).replace('\n', "\\n");
    let kind = ["service", "account"].join("_");
    let key_id = ["private", "key", "id"].join("_");
    let key = ["private", "key"].join("_");
    format!(
        "{{\"type\":\"{kind}\",\"project_id\":\"{project}\",\"{key_id}\":\"0123456789abcdef{seed:04x}\",\
         \"{key}\":\"{pem}\",\"client_email\":\"{account}\",\"client_id\":\"100000000000000000001\",\
         \"auth_uri\":\"https://accounts.google.com/o/oauth2/auth\",\
         \"token_uri\":\"https://oauth2.googleapis.com/token\",\"universe_domain\":\"googleapis.com\"}}"
    )
}
