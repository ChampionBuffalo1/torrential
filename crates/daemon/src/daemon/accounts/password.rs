//! Argon2id hashes of passwords, and the rules a new password follows.

use argon2::{ARGON2ID_IDENT, Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use torrential_core::{Error, ErrorCode};
use unicode_normalization::UnicodeNormalization;

/// OWASP's parameters for Argon2id: 19 MiB of memory and 2 passes, on 1 lane.
const MEMORY_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;

/// SecLists' Passwords/Common-Credentials/10k-most-common.txt (MIT), all lowercase.
const COMMON: &str = include_str!("common-passwords.txt");

/// What a sign-in for a missing user checks the password against, so it takes as long as one for
/// a user who is there.
pub(super) const DUMMY: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$KgAmpt4czoRS1CmrDxtTPA$Cy1kBfybf7sI+OUAOKBKwpfOJ4TRDgnn1wLID3U6h0s";

fn argon2() -> Argon2<'static> {
    let params = Params::new(MEMORY_KIB, PASSES, 1, None).expect("OWASP's parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

fn normalized(password: &str) -> String {
    password.nfkc().collect()
}

pub(super) fn hash(password: &str) -> Result<String, Error> {
    argon2()
        .hash_password(normalized(password).as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|e| Error::internal(format!("cannot hash a password: {e}")))
}

pub(super) fn verify(password: &str, phc: &str) -> bool {
    argon2().verify_password(normalized(password).as_bytes(), phc).is_ok()
}

pub(super) fn weak(phc: &str) -> bool {
    let Ok(hash) = PasswordHash::new(phc) else { return true };
    let Ok(params) = Params::try_from(&hash) else { return true };
    hash.algorithm != ARGON2ID_IDENT || params.m_cost() < MEMORY_KIB || params.t_cost() < PASSES
}

pub(super) fn check(name: &str, password: &str) -> Result<(), Error> {
    let password = normalized(password);
    if !(8..=256).contains(&password.chars().count()) {
        return Err(Error::new(ErrorCode::Usage, "A password needs 8 to 256 characters, so choose another."));
    }
    let lower = password.to_lowercase();
    if lower == name.to_lowercase() || COMMON.lines().any(|common| common == lower) {
        return Err(Error::new(ErrorCode::Usage, "That password is too common, so choose another."));
    }
    Ok(())
}
