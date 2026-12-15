//! Operator PIN: stored as a salted, iterated SHA-256 digest; never in clear text.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::{Db, DbError};

pub const PIN_KEY: &str = "operator.pin";
/// Used until the operator sets their own; the UI nudges them to change it.
pub const DEFAULT_PIN: &str = "0000";
pub const ITERATIONS: u32 = 100_000;
const SALT_BYTES: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinRecord {
    salt: String,
    hash: String,
    iterations: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum PinError {
    #[error("PIN must be 4 to 8 digits")]
    BadFormat,
    #[error("current PIN is incorrect")]
    WrongCurrent,
    #[error("could not generate a random salt")]
    Random,
    #[error(transparent)]
    Db(#[from] DbError),
}

pub fn is_valid_format(pin: &str) -> bool {
    (4..=8).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Iterated `H(prev || salt || pin)` so brute-forcing a leaked database costs `iterations` hashes per guess.
pub fn hash_pin(pin: &str, salt: &[u8], iterations: u32) -> String {
    let mut digest = Sha256::new().chain_update(salt).chain_update(pin.as_bytes()).finalize();
    for _ in 1..iterations.max(1) {
        digest = Sha256::new().chain_update(digest).chain_update(salt).chain_update(pin.as_bytes()).finalize();
    }
    hex(&digest)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn make_record(pin: &str, iterations: u32) -> Result<PinRecord, PinError> {
    let mut salt = [0u8; SALT_BYTES];
    getrandom::fill(&mut salt).map_err(|_| PinError::Random)?;
    Ok(PinRecord { hash: hash_pin(pin, &salt, iterations), salt: hex(&salt), iterations })
}

fn record_matches(rec: &PinRecord, pin: &str) -> bool {
    // The salt is stored as hex text; hashing the text form keeps verify independent of decoding.
    constant_time_eq(&hash_pin(pin, rec.salt.as_bytes(), rec.iterations), &rec.hash)
}

pub fn is_default_pin(db: &Db) -> Result<bool, DbError> {
    Ok(db.get_setting::<PinRecord>(PIN_KEY)?.is_none())
}

pub fn verify_pin(db: &Db, pin: &str) -> Result<bool, DbError> {
    Ok(match db.get_setting::<PinRecord>(PIN_KEY)? {
        Some(rec) => record_matches(&rec, pin),
        None => constant_time_eq(pin, DEFAULT_PIN),
    })
}

pub fn change_pin(db: &Db, current: &str, new: &str) -> Result<(), PinError> {
    if !is_valid_format(new) {
        return Err(PinError::BadFormat);
    }
    if !verify_pin(db, current)? {
        return Err(PinError::WrongCurrent);
    }
    let mut rec = make_record(new, ITERATIONS)?;
    // Store the salt as text bytes so `record_matches` hashes exactly what was hashed here.
    rec.hash = hash_pin(new, rec.salt.as_bytes(), rec.iterations);
    db.set_setting(PIN_KEY, &rec)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_deterministic_and_salt_and_pin_sensitive() {
        let a = hash_pin("1234", b"salt", 10);
        assert_eq!(a, hash_pin("1234", b"salt", 10));
        assert_ne!(a, hash_pin("1235", b"salt", 10));
        assert_ne!(a, hash_pin("1234", b"other", 10));
        assert_ne!(a, hash_pin("1234", b"salt", 11));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn format_rules() {
        assert!(is_valid_format("1234"));
        assert!(is_valid_format("12345678"));
        assert!(!is_valid_format("123"));
        assert!(!is_valid_format("123456789"));
        assert!(!is_valid_format("12a4"));
        assert!(!is_valid_format("１２３４"));
    }

    #[test]
    fn default_pin_works_until_changed() {
        let db = Db::open_in_memory().unwrap();
        assert!(is_default_pin(&db).unwrap());
        assert!(verify_pin(&db, DEFAULT_PIN).unwrap());
        assert!(!verify_pin(&db, "1111").unwrap());
    }

    #[test]
    fn change_then_verify_and_old_pin_stops_working() {
        let db = Db::open_in_memory().unwrap();
        change_pin(&db, DEFAULT_PIN, "4821").unwrap();
        assert!(!is_default_pin(&db).unwrap());
        assert!(verify_pin(&db, "4821").unwrap());
        assert!(!verify_pin(&db, DEFAULT_PIN).unwrap());
        assert!(!verify_pin(&db, "").unwrap());
    }

    #[test]
    fn stored_value_is_not_the_pin_and_salts_differ() {
        let db1 = Db::open_in_memory().unwrap();
        let db2 = Db::open_in_memory().unwrap();
        change_pin(&db1, DEFAULT_PIN, "4821").unwrap();
        change_pin(&db2, DEFAULT_PIN, "4821").unwrap();
        let r1: serde_json::Value = db1.get_setting(PIN_KEY).unwrap().unwrap();
        let r2: serde_json::Value = db2.get_setting(PIN_KEY).unwrap().unwrap();
        assert!(!r1.to_string().contains("4821"));
        assert_ne!(r1["salt"], r2["salt"]);
        assert_ne!(r1["hash"], r2["hash"]);
    }

    #[test]
    fn change_requires_correct_current_and_valid_new() {
        let db = Db::open_in_memory().unwrap();
        assert!(matches!(change_pin(&db, "9999", "4821"), Err(PinError::WrongCurrent)));
        assert!(matches!(change_pin(&db, DEFAULT_PIN, "12"), Err(PinError::BadFormat)));
        assert!(is_default_pin(&db).unwrap(), "failed changes must not store anything");
    }
}
