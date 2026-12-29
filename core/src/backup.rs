//! Копія акаунтів під паролем, яку можна перенести на інший комп'ютер. Формат той самий, що у версії на C#.

use crate::tr;
use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce, Tag};

use crate::api::ApiError;
use crate::models::Account;

pub const MIN_PASSWORD: usize = 8;
const MAGIC: &[u8] = b"RBXACC1\n";
const SALT: usize = 16;
const NONCE: usize = 12;
const TAG: usize = 16;
const ITERATIONS: u32 = 600_000;

pub fn create(accounts: &[Account], password: &str) -> Result<Vec<u8>, ApiError> {
    let broken = |_| ApiError::from(tr!("Could not create the backup."));
    let mut data = serde_json::to_vec(accounts).map_err(|_| broken(()))?;
    let (mut salt, mut nonce) = ([0; SALT], [0; NONCE]);
    getrandom::fill(&mut salt).and_then(|()| getrandom::fill(&mut nonce)).map_err(|_| broken(()))?;
    let tag = cipher(password, &salt).encrypt_in_place_detached(Nonce::from_slice(&nonce), MAGIC, &mut data).map_err(|_| broken(()))?;
    Ok([MAGIC, &salt, &nonce, &tag, &data].concat())
}

pub fn open(file: &[u8], password: &str) -> Result<Vec<Account>, ApiError> {
    let body = file.strip_prefix(MAGIC).filter(|b| b.len() >= SALT + NONCE + TAG).ok_or(tr!("This is not a backup made by this app."))?;
    let (salt, rest) = body.split_at(SALT);
    let (nonce, rest) = rest.split_at(NONCE);
    let (tag, data) = rest.split_at(TAG);
    let mut plain = data.to_vec();
    let opened = cipher(password, salt).decrypt_in_place_detached(Nonce::from_slice(nonce), MAGIC, &mut plain, Tag::from_slice(tag)).is_ok();
    opened.then(|| serde_json::from_slice(&plain).ok()).flatten().ok_or_else(|| tr!("Wrong password or a damaged file.").into())
}

fn cipher(password: &str, salt: &[u8]) -> Aes256Gcm {
    let key = pbkdf2::pbkdf2_hmac_array::<sha2::Sha256, 32>(password.as_bytes(), salt, ITERATIONS);
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key))
}
