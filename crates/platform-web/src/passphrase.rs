//! The derivation of the web vault's key from a passphrase (SEC-078, ADR-0018 decision 1):
//! Argon2id version 0x13 at the cost of the `passphrase` record, 32 bytes of output, through the
//! workspace's `argon2` (RFC 9106), with the memory of the derivation supplied here and
//! overwritten as soon as the derivation ends, and with it the stack the derivation used, where
//! the hash leaves copies of its output and of its blocks. Plain Rust, compiled for every target
//! and tested on the desktop; the browser code (`crate::vault_web`) only hands the result to
//! WebCrypto.
//!
//! The record, its reader and the bounds of the cost are the ports' ([`firecraft_ports::vault`]),
//! since the fakes and the fuzz harness read them too. Nothing here wraps or unwraps: that is
//! WebCrypto's (LOC-018).

use argon2::{Algorithm, Argon2, AssociatedData, Block, ParamsBuilder, Version};
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::vault::{
    Cost, DERIVED_KEY_LEN, PassphraseRecord, check_passphrase, derivation_failed,
};
use zeroize::Zeroize;

/// The key derived from a passphrase. Its bytes are handed to WebCrypto's `importKey` and to
/// nothing else, and are overwritten when the value is dropped (SEC-078, LOC-014); its `Debug`
/// form shows nothing of them.
#[derive(Debug)]
pub struct DerivedKey(SecretBytes);

impl DerivedKey {
    /// The 32 bytes, for `importKey` alone.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }
}

/// Whether `text` must be normalized to NFC by the browser before it is used: text that is all
/// ASCII is already in NFC, since no ASCII character decomposes or composes, and is used as it
/// is, so that its bytes are never copied into a string of the page's script.
#[must_use]
pub fn needs_normalizing(text: &str) -> bool {
    !text.is_ascii()
}

/// The UTF-8 of a text of the page's script, given as its UTF-16 code units. It is written one
/// character after another into a buffer that has room for the longest text of so many units and
/// erases itself. The binding's own reading of a string writes the ASCII at its start first and
/// makes room for the rest afterwards, which can leave that start behind in memory (SEC-078).
///
/// # Errors
///
/// `vault.passphrase.derivation_failed` for half of a surrogate pair, which no text of Rust's
/// becomes.
pub fn from_utf16(units: impl ExactSizeIterator<Item = u16>) -> Result<SecretBytes, Error> {
    // A unit is at most three bytes of UTF-8; a pair of them is four.
    let mut bytes = SecretBytes::with_capacity(units.len().saturating_mul(3));
    for character in char::decode_utf16(units) {
        let mut one = [0_u8; 4];
        let written = bytes.extend_within_capacity(
            character
                .map_err(|_| derivation_failed())?
                .encode_utf8(&mut one)
                .as_bytes(),
        );
        one.zeroize();
        if !written {
            return Err(derivation_failed());
        }
    }
    Ok(bytes)
}

/// Checks a passphrase already in NFC against the rule of SEC-078 and returns its UTF-8 bytes,
/// which the derivation takes.
///
/// # Errors
///
/// `vault.passphrase.too_short`; `vault.passphrase.derivation_failed` for bytes that are not
/// UTF-8, which no text field gives.
pub fn checked(normalized: &[u8]) -> Result<&[u8], Error> {
    let text = std::str::from_utf8(normalized).map_err(|_| derivation_failed())?;
    check_passphrase(text)?;
    Ok(normalized)
}

/// Derives the key of `record` from `passphrase`, the UTF-8 bytes of a passphrase in NFC that
/// [`checked`] accepted. The cost is checked again first, so no cost outside the bounds is ever
/// derived.
///
/// # Errors
///
/// The errors of [`Cost::check`]; `vault.passphrase.derivation_failed` when the memory of the
/// derivation cannot be had or Argon2 refuses a parameter.
pub fn derive(passphrase: &[u8], record: &PassphraseRecord) -> Result<DerivedKey, Error> {
    record.cost.check()?;
    // The key is written straight into a buffer that erases itself, allocated once at its size.
    let mut out = SecretBytes::with_capacity(DERIVED_KEY_LEN);
    let written = out.fill_room(|room| {
        let room = room
            .get_mut(..DERIVED_KEY_LEN)
            .ok_or_else(derivation_failed)?;
        argon2id(
            passphrase,
            &record.salt,
            &Inputs::default(),
            record.cost,
            room,
        )?;
        Ok::<usize, Error>(DERIVED_KEY_LEN)
    })?;
    if written != DERIVED_KEY_LEN {
        return Err(derivation_failed());
    }
    Ok(DerivedKey(out))
}

/// The inputs of Argon2 this vault leaves empty: the secret `K` and the associated data `X` of
/// RFC 9106. Only the test of the RFC's own vector gives them.
#[derive(Default)]
pub(crate) struct Inputs<'a> {
    pub(crate) secret: &'a [u8],
    pub(crate) data: &'a [u8],
}

/// How much of the stack is overwritten after a derivation: at least four times what the
/// derivation reaches in WebAssembly, and a thirty-second of the stack a page has.
const STACK_USED: usize = 32 * 1024;

/// Argon2id version 0x13 of `password` and `salt` at `cost` into `out`, in memory allocated here
/// and overwritten before it is freed, whether the derivation succeeded or not. The stack that the
/// derivation used is overwritten too.
pub(crate) fn argon2id(
    password: &[u8],
    salt: &[u8],
    inputs: &Inputs<'_>,
    cost: Cost,
    out: &mut [u8],
) -> Result<(), Error> {
    let derived = argon2id_on_the_stack(password, salt, inputs, cost, out);
    overwrite_stack();
    derived
}

/// Overwrites the [`STACK_USED`] bytes of the stack below the caller's frame, where the functions
/// it called before had theirs. `argon2` erases the blocks it knows of, but BLAKE2b's state and its
/// output, which are the derived key, and the blocks its compression returns by value stay in
/// frames that ended; in WebAssembly those lie in the module's memory until something else is
/// called as deep (SEC-078). Never inlined, so that its frame begins where theirs did.
#[inline(never)]
fn overwrite_stack() {
    let mut used = [0_u8; STACK_USED];
    used.zeroize();
}

/// The derivation of [`argon2id`], in frames of its own below its caller's: never inlined, so that
/// [`overwrite_stack`], called from the same place, covers every one of them.
#[inline(never)]
fn argon2id_on_the_stack(
    password: &[u8],
    salt: &[u8],
    inputs: &Inputs<'_>,
    cost: Cost,
    out: &mut [u8],
) -> Result<(), Error> {
    let data = AssociatedData::new(inputs.data).map_err(|_| derivation_failed())?;
    let params = ParamsBuilder::new()
        .m_cost(cost.memory_kib)
        .t_cost(cost.passes)
        .p_cost(cost.lanes)
        .output_len(out.len())
        .data(data)
        .build()
        .map_err(|_| derivation_failed())?;
    let argon2 =
        Argon2::new_with_secret(inputs.secret, Algorithm::Argon2id, Version::V0x13, params)
            .map_err(|_| derivation_failed())?;
    let blocks = argon2.params().block_count();
    let mut memory: Vec<Block> = Vec::new();
    // The memory is asked for once and as a whole, so a page that cannot have it is told so
    // here (`derivation_failed`) and the allocation never moves the blocks while they are used.
    memory
        .try_reserve_exact(blocks)
        .map_err(|_| derivation_failed())?;
    memory.resize(blocks, Block::new());
    let derived = argon2.hash_password_into_with_memory(password, salt, out, &mut memory);
    for block in &mut memory {
        block.zeroize();
    }
    derived.map_err(|_| derivation_failed())
}

#[cfg(test)]
mod tests;
