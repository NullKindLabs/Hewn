//! Embedded, signed static model catalog. The build embeds a public key only; the signing key
//! stays outside the app. Model weights are fetched by the download service only after an
//! explicit user action.

use hewn_core::packs::{verify_catalog_envelope, CatalogError, VerifiedCatalog};

/// Catalog key id. The secret key is kept by the maintainers, never in the app or repository.
pub const CATALOG_KEY_ID: &str = "afterquill-2026";
/// Hex-encoded Ed25519 public key for the embedded catalog (see catalog/README.md).
pub const CATALOG_PUBLIC_KEY_HEX: &str = "cc5972a6d7aa074cd4a09c0fbad6dd763793e272bfc55257e241b97412aca0b9";
/// Signed catalog envelope shipped with the app.
pub const EMBEDDED_CATALOG_JSON: &str = include_str!("../../../catalog/catalog.json");

pub fn trusted_catalog_keys() -> Vec<(String, String)> {
    vec![(CATALOG_KEY_ID.to_string(), CATALOG_PUBLIC_KEY_HEX.to_string())]
}

/// Parse and cryptographically verify the catalog embedded in this build.
pub fn embedded_catalog() -> Result<VerifiedCatalog, CatalogError> {
    verify_catalog_envelope(EMBEDDED_CATALOG_JSON, &trusted_catalog_keys())
}
