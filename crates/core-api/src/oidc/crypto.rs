// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Client secrets (Argon2id), PKCE S256, and ES256 signing keys sealed with the vault.

use crate::vault::TokenVault;
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use p256::ecdsa::SigningKey;
use p256::elliptic_curve::sec1::Coordinates;
use p256::pkcs8::EncodePrivateKey;
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::model::{ID_TOKEN_TTL_SECS, KEY_PUBLISH_SKEW_SECS};

/// Tokens, salts, and key bytes use `rand::rng()` (`ThreadRng`: ChaCha12
/// reseeded from the OS). Fail the build if that generator stops being a CSPRNG.
const _: fn() = || {
    fn assert_csprng<R: rand::CryptoRng>() {}
    assert_csprng::<rand::rngs::ThreadRng>();
};

pub fn random_url_safe(nbytes: usize) -> String {
    let mut buf = vec![0u8; nbytes];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn new_client_id() -> String {
    format!("svc_{}", random_url_safe(16))
}

pub fn new_secret() -> String {
    format!("svs_{}", random_url_safe(32))
}

pub fn new_code() -> String {
    format!("svcd_{}", random_url_safe(32))
}

pub fn new_access_token() -> String {
    format!("svat_{}", random_url_safe(32))
}

pub fn new_refresh_token() -> String {
    format!("svrt_{}", random_url_safe(32))
}

pub fn sha256(data: &str) -> Vec<u8> {
    Sha256::digest(data.as_bytes()).to_vec()
}

/// Left half of SHA-256, base64url. Binds the access token to the ID token.
pub fn at_hash(access_token: &str) -> String {
    let digest = Sha256::digest(access_token.as_bytes());
    URL_SAFE_NO_PAD.encode(&digest[..16])
}

pub fn s256_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn valid_verifier(v: &str) -> bool {
    (43..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

pub fn valid_challenge(v: &str) -> bool {
    (43..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn hash_secret(secret: &str) -> Result<String, ()> {
    // 16 bytes is argon2's recommended salt length, same as the 0.5 hasher.
    let mut salt_raw = [0u8; 16];
    rand::rng().fill_bytes(&mut salt_raw);
    Argon2::default()
        .hash_password_with_salt(secret.as_bytes(), &salt_raw)
        .map(|h| h.to_string())
        .map_err(|_| ())
}

pub fn verify_secret(secret: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(secret.as_bytes(), &parsed)
        .is_ok()
}

fn dummy_phc() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| hash_secret("oidc-unknown-client").expect("argon2 dummy hash"))
}

/// How many Argon2id hashes may run at once. Each one takes about 19 MiB.
const ARGON2_PERMITS: usize = 2;
/// How long a request waits for a free slot before the token endpoint says to retry.
const ARGON2_QUEUE: Duration = Duration::from_millis(200);
static ARGON2_SLOTS: Semaphore = Semaphore::const_new(ARGON2_PERMITS);

/// Run `work` on the blocking pool while holding an Argon2 slot. `Err(())` means the queue
/// was full: the caller should answer 503 instead of starting another hash.
async fn with_argon2_slot<T>(
    slots: &Semaphore,
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ()>
where
    T: Send + 'static,
{
    let permit = match tokio::time::timeout(wait, slots.acquire()).await {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) | Err(_) => return Err(()),
    };
    let out = tokio::task::spawn_blocking(work).await.map_err(|_| ())?;
    drop(permit);
    Ok(out)
}

/// Argon2id (~19 MiB) must not run on the async runtime. `hash` is `None` for an unknown
/// client: verify against a fixed hash so the response time does not reveal that.
/// `Err(())` means every slot was busy.
pub async fn check_secret(secret: String, hash: Option<String>) -> Result<bool, ()> {
    with_argon2_slot(&ARGON2_SLOTS, ARGON2_QUEUE, move || {
        let stored = hash.unwrap_or_else(|| dummy_phc().to_string());
        verify_secret(&secret, &stored)
    })
    .await
}

pub async fn hash_secret_async(secret: String) -> Result<String, ()> {
    with_argon2_slot(&ARGON2_SLOTS, ARGON2_QUEUE, move || hash_secret(&secret)).await?
}

fn signing_aad(kid: &str) -> Vec<u8> {
    format!("oidc_signing_key:{kid}").into_bytes()
}

pub struct ActiveSigner {
    pub kid: String,
    pub encoding: EncodingKey,
}

#[derive(Debug)]
pub enum KeyError {
    Db,
    Vault,
    Key,
}

impl From<sqlx::Error> for KeyError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "OIDC signing key database error");
        KeyError::Db
    }
}

struct GeneratedKey {
    kid: String,
    public_jwk: serde_json::Value,
    der: Zeroizing<Vec<u8>>,
}

fn generate_key() -> Result<GeneratedKey, KeyError> {
    let signing = loop {
        let mut raw = [0u8; 32];
        rand::rng().fill_bytes(&mut raw);
        if let Ok(key) = SigningKey::from_bytes(&raw.into()) {
            break key;
        }
    };
    let der = signing
        .to_pkcs8_der()
        .map_err(|_| KeyError::Key)?
        .as_bytes()
        .to_vec();
    let point = signing.verifying_key().to_sec1_point(false);
    let Coordinates::Uncompressed { x, y } = point.coordinates() else {
        return Err(KeyError::Key);
    };
    let kid = random_url_safe(8);
    let public_jwk = serde_json::json!({
        "kty": "EC",
        "crv": "P-256",
        "x": URL_SAFE_NO_PAD.encode(x),
        "y": URL_SAFE_NO_PAD.encode(y),
        "use": "sig",
        "alg": "ES256",
        "kid": kid,
    });
    Ok(GeneratedKey {
        kid,
        public_jwk,
        der: Zeroizing::new(der),
    })
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    kid: String,
    key_version: i16,
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,
}

fn signer_from_row(vault: &TokenVault, row: KeyRow) -> Result<ActiveSigner, KeyError> {
    let der = vault
        .decrypt_bytes(
            row.key_version,
            &row.ciphertext,
            &row.nonce,
            &signing_aad(&row.kid),
        )
        .map_err(|e| {
            tracing::error!(error = %e, kid = %row.kid, "OIDC signing key could not be unsealed");
            KeyError::Vault
        })?;
    Ok(ActiveSigner {
        kid: row.kid,
        encoding: EncodingKey::from_ec_der(&der),
    })
}

async fn insert_key(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    vault: &TokenVault,
    generated: &GeneratedKey,
) -> Result<(), KeyError> {
    let sealed = vault
        .encrypt_bytes(&generated.der, &signing_aad(&generated.kid))
        .map_err(|_| KeyError::Vault)?;
    sqlx::query(
        "INSERT INTO oidc_signing_keys (kid, public_jwk, key_version, ciphertext, nonce)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&generated.kid)
    .bind(&generated.public_jwk)
    .bind(sealed.key_version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn load_active_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Option<KeyRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT kid, key_version, ciphertext, nonce FROM oidc_signing_keys
         WHERE retired_at IS NULL ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await
}

/// The key new tokens are signed with. Creates one on a fresh install.
pub async fn ensure_signer(db: &PgPool, vault: &TokenVault) -> Result<ActiveSigner, KeyError> {
    if let Some(row) = sqlx::query_as::<_, KeyRow>(
        "SELECT kid, key_version, ciphertext, nonce FROM oidc_signing_keys
         WHERE retired_at IS NULL ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?
    {
        return signer_from_row(vault, row);
    }
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7240023)")
        .execute(&mut *tx)
        .await?;
    if let Some(row) = load_active_row(&mut tx).await? {
        tx.commit().await?;
        return signer_from_row(vault, row);
    }
    let generated = generate_key()?;
    insert_key(&mut tx, vault, &generated).await?;
    let kid = generated.kid.clone();
    tx.commit().await?;
    let row = sqlx::query_as(
        "SELECT kid, key_version, ciphertext, nonce FROM oidc_signing_keys WHERE kid = $1",
    )
    .bind(&kid)
    .fetch_one(db)
    .await?;
    signer_from_row(vault, row)
}

/// Retire the current key and insert the next one. The caller commits, so the audit row can
/// share this transaction. The old key stays published until its ID tokens expire.
pub async fn rotate_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    vault: &TokenVault,
) -> Result<String, KeyError> {
    let generated = generate_key()?;
    sqlx::query("SELECT pg_advisory_xact_lock(7240023)")
        .execute(&mut **tx)
        .await?;
    let publish_for = ID_TOKEN_TTL_SECS as i32 + KEY_PUBLISH_SKEW_SECS;
    sqlx::query(
        "UPDATE oidc_signing_keys
         SET retired_at = NOW(), publish_until = NOW() + make_interval(secs => $1)
         WHERE retired_at IS NULL",
    )
    .bind(publish_for)
    .execute(&mut **tx)
    .await?;
    insert_key(tx, vault, &generated).await?;
    Ok(generated.kid)
}

#[cfg(test)]
pub async fn rotate(db: &PgPool, vault: &TokenVault) -> Result<String, KeyError> {
    let mut tx = db.begin().await?;
    let kid = rotate_tx(&mut tx, vault).await?;
    tx.commit().await?;
    forget_jwks_cache();
    Ok(kid)
}

const JWKS_CACHE_TTL: Duration = Duration::from_secs(30);
static JWKS_CACHE: Mutex<Option<(Instant, serde_json::Value)>> = Mutex::new(None);

pub fn forget_jwks_cache() {
    *JWKS_CACHE.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn cached_jwks() -> Option<serde_json::Value> {
    let guard = JWKS_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let (at, body) = guard.as_ref()?;
    (at.elapsed() < JWKS_CACHE_TTL).then(|| body.clone())
}

pub async fn jwks(db: &PgPool, vault: &TokenVault) -> Result<serde_json::Value, KeyError> {
    if let Some(hit) = cached_jwks() {
        return Ok(hit);
    }
    ensure_signer(db, vault).await?;
    let rows: Vec<(serde_json::Value,)> = sqlx::query_as(
        "SELECT public_jwk FROM oidc_signing_keys
         WHERE retired_at IS NULL OR publish_until > NOW()
         ORDER BY created_at",
    )
    .fetch_all(db)
    .await?;
    let keys: Vec<serde_json::Value> = rows.into_iter().map(|(j,)| j).collect();
    let body = serde_json::json!({ "keys": keys });
    *JWKS_CACHE.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((Instant::now(), body.clone()));
    Ok(body)
}

/// Move signing keys sealed with an older vault key onto the active key. Called at startup,
/// the same moment tunnel secrets are re-sealed. ESI refresh tokens move on their own refresh.
pub async fn reseal_signing_keys(db: &PgPool, vault: &TokenVault) -> Result<usize, KeyError> {
    let active = vault.active_version();
    let rows: Vec<KeyRow> = sqlx::query_as(
        "SELECT kid, key_version, ciphertext, nonce FROM oidc_signing_keys
         WHERE key_version <> $1",
    )
    .bind(active)
    .fetch_all(db)
    .await?;
    let mut moved = 0;
    for row in rows {
        let kid = row.kid.clone();
        let der = vault
            .decrypt_bytes(
                row.key_version,
                &row.ciphertext,
                &row.nonce,
                &signing_aad(&kid),
            )
            .map_err(|e| {
                tracing::error!(error = %e, kid = %kid, "OIDC signing key could not be re-sealed");
                KeyError::Vault
            })?;
        let sealed = vault
            .encrypt_bytes(&der, &signing_aad(&kid))
            .map_err(|_| KeyError::Vault)?;
        sqlx::query(
            "UPDATE oidc_signing_keys
             SET key_version = $1, ciphertext = $2, nonce = $3
             WHERE kid = $4 AND key_version = $5",
        )
        .bind(sealed.key_version)
        .bind(&sealed.ciphertext)
        .bind(&sealed.nonce)
        .bind(&kid)
        .bind(row.key_version)
        .execute(db)
        .await?;
        moved += 1;
    }
    if moved > 0 {
        forget_jwks_cache();
        tracing::info!(moved, to = active, "OIDC signing keys re-sealed");
    }
    Ok(moved)
}

pub async fn public_jwk_by_kid(
    db: &PgPool,
    kid: &str,
) -> Result<Option<serde_json::Value>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT public_jwk FROM oidc_signing_keys
         WHERE kid = $1 AND (retired_at IS NULL OR publish_until > NOW())",
    )
    .bind(kid)
    .fetch_optional(db)
    .await
}

pub fn sign_jwt(
    signer: &ActiveSigner,
    claims: &serde_json::Value,
) -> Result<String, jsonwebtoken::errors::Error> {
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(signer.kid.clone());
    header.typ = Some("JWT".into());
    encode(&header, claims, &signer.encoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_matches_a_known_verifier() {
        // RFC 7636 appendix B. The same bytes sha2 0.10 stored and sha2 0.11 must keep.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = s256_challenge(verifier);
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(valid_verifier(verifier));
        assert!(valid_challenge(&challenge));
        assert!(ct_eq(&challenge, &s256_challenge(verifier)));
        assert!(!ct_eq(&challenge, &s256_challenge(&format!("{verifier}x"))));
        assert!(!valid_verifier("short"));
        assert!(!valid_verifier(&"a".repeat(43).replace('a', " ")));
    }

    #[test]
    fn stored_sha256_and_at_hash_match_known_vectors() {
        // FIPS 180-4 SHA-256("abc"), and the raw digest bytes written for auth codes,
        // refresh tokens, access tokens, and session tokens.
        assert_eq!(
            hex::encode(sha256("abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex::encode(sha256("svcd_code-vector")),
            "5a264a60789f2d71b4adb42f87549edd90a00af1f24c1b2bdce67aa22af729ee"
        );
        assert_eq!(
            hex::encode(sha256("svrt_refresh-vector")),
            "91e275642aa2e3b61c840777c8ae2f7183aa9eff3a97b364e1bc1f2abee65802"
        );
        assert_eq!(
            hex::encode(sha256("svat_fixed-token-vector")),
            "fcae745cb22b61423b832f86cde28e6e31e371cf125247d923e62d6475d55390"
        );
        // OIDC at_hash: base64url of the left half of SHA-256(access token).
        assert_eq!(at_hash("svat_oidc-access-vector"), "4nfAwq53JVYd7wDIFuq-7w");
    }

    #[test]
    fn secret_hash_verifies_and_rejects() {
        let secret = new_secret();
        let hash = hash_secret(&secret).unwrap();
        assert!(verify_secret(&secret, &hash));
        assert!(!verify_secret("svs_wrong", &hash));
        assert!(!hash.contains(&secret));
        // Same Argon2id cost as 0.5's defaults: 19 MiB, 2 passes, 1 lane.
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    }

    /// PHC string produced by argon2 0.5.3 `Argon2::default()` (Argon2id v19,
    /// m=19456, t=2, p=1, 16-byte salt) for `svs_argon2_0_5_fixture`.
    /// Verification must keep accepting hashes already stored for clients.
    #[test]
    fn argon2_0_5_phc_still_verifies() {
        const SECRET: &str = "svs_argon2_0_5_fixture";
        const PHC: &str = "$argon2id$v=19$m=19456,t=2,p=1$EREREREREREREREREREREQ$0VgyBVtmgiluOFEHgq9oMS8/q3q0CvlmiV0Ake7RuxU";
        assert!(verify_secret(SECRET, PHC));
        assert!(!verify_secret("svs_wrong", PHC));
        assert!(PHC.contains("m=19456,t=2,p=1"));
    }

    #[test]
    fn generated_key_signs_and_round_trips_through_jwk() {
        let generated = generate_key().unwrap();
        let signer = ActiveSigner {
            kid: generated.kid.clone(),
            encoding: EncodingKey::from_ec_der(&generated.der),
        };
        let claims = serde_json::json!({"sub": "abc", "exp": 4_000_000_000i64});
        let token = sign_jwt(&signer, &claims).unwrap();
        let header = jsonwebtoken::decode_header(&token).unwrap();
        assert_eq!(header.kid.as_deref(), Some(generated.kid.as_str()));
        assert_eq!(header.alg, Algorithm::ES256);
        let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(generated.public_jwk).unwrap();
        let key = jsonwebtoken::DecodingKey::from_jwk(&jwk).unwrap();
        let mut validation = jsonwebtoken::Validation::new(Algorithm::ES256);
        validation.validate_aud = false;
        validation.set_required_spec_claims(&["exp"]);
        let data = jsonwebtoken::decode::<serde_json::Value>(&token, &key, &validation).unwrap();
        assert_eq!(data.claims["sub"], "abc");
    }

    #[tokio::test]
    async fn argon2_queue_rejects_when_every_slot_is_held() {
        let slots = Semaphore::new(1);
        let held = slots.acquire().await.unwrap();
        let started = Instant::now();
        let wait = Duration::from_millis(40);
        let result = with_argon2_slot(&slots, wait, || true).await;
        assert!(result.is_err(), "a full queue must not start another hash");
        assert!(started.elapsed() >= wait);
        assert!(started.elapsed() < Duration::from_millis(500));
        drop(held);
        assert_eq!(with_argon2_slot(&slots, wait, || 7).await, Ok(7));
    }
}
