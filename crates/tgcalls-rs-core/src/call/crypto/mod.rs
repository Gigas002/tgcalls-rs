//! The cryptography of WebRTC, in Rust. `str0m`'s own choice of the same libraries brings a
//! library in C with it, only to make certificates.

mod certificate;
mod hash;
mod srtp;

use str0m::crypto::CryptoProvider;
use str0m::crypto::dtls::DtlsProvider;

pub(super) use certificate::certificate;
pub(super) use srtp::Srtp;

#[cfg(test)]
mod tests;

/// Everything but the handshake, and the handshake.
pub(super) fn with(dtls_provider: &'static dyn DtlsProvider) -> CryptoProvider {
    CryptoProvider {
        srtp_provider: &Srtp,
        sha1_hmac_provider: &hash::Hashes,
        sha1_provider: &hash::Hashes,
        sha256_provider: &hash::Hashes,
        dtls_provider,
    }
}
