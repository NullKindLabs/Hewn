//! Embedded, signed static model catalog. The build embeds a public key only; the signing key
//! stays outside the app. Model weights are fetched by the download service only after an
//! explicit user action.

use hewn_core::packs::{verify_catalog_envelope, CatalogError, VerifiedCatalog};

/// Development catalog key id. Production releases should rotate this and keep the secret in
/// protected release CI, never in the app or repository.
pub const CATALOG_KEY_ID: &str = "hewn-dev-2026";
/// Hex-encoded Ed25519 public key for the embedded catalog (dev key; see catalog/README.md).
pub const CATALOG_PUBLIC_KEY_HEX: &str = "0eb3dad8a4274eab6350b6b92246505b22d6c19dac3b6ab223d2650c25384314";
/// Signed catalog envelope shipped with the app.
pub const EMBEDDED_CATALOG_JSON: &str = include_str!("../../../catalog/catalog.json");

pub fn trusted_catalog_keys() -> Vec<(String, String)> {
    vec![(CATALOG_KEY_ID.to_string(), CATALOG_PUBLIC_KEY_HEX.to_string())]
}

/// Parse and cryptographically verify the catalog embedded in this build.
pub fn embedded_catalog() -> Result<VerifiedCatalog, CatalogError> {
    verify_catalog_envelope(EMBEDDED_CATALOG_JSON, &trusted_catalog_keys())
}
