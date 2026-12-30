//! The certificate a call shows its peer. Nobody vouches for it: the peer is told its
//! fingerprint through Telegram, encrypted with the call's key, and looks at nothing else.

use std::time::Duration;

use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::EncodePrivateKey;
use str0m::crypto::dtls::DtlsCert;
use x509_cert::builder::profile::BuilderProfile;
use x509_cert::builder::{Builder, CertificateBuilder, Error};
use x509_cert::certificate::TbsCertificate;
use x509_cert::der::Encode;
use x509_cert::der::asn1::UtcTime;
use x509_cert::ext::Extension;
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{SubjectPublicKeyInfo, SubjectPublicKeyInfoRef};
use x509_cert::time::{Time, Validity};

#[cfg(test)]
mod tests;

/// The name WebRTC gives its certificates.
const NAME: &str = "CN=WebRTC";
/// From 2000 to 2050, in seconds since 1970. The core knows no date, and with a wrong clock a
/// certificate of today would be one of another day.
const SINCE: Duration = Duration::from_secs(946_684_800);
const UNTIL: Duration = Duration::from_secs(2_524_607_999);

/// A new certificate, with a key of its own. `None` if there is no randomness to be had.
pub(in crate::call) fn certificate() -> Option<DtlsCert> {
    make().ok()
}

fn make() -> Result<DtlsCert, Box<dyn std::error::Error>> {
    let key = SigningKey::try_generate()?;
    let mut serial = [0; 16];
    getrandom::fill(&mut serial)?;
    let certificate = CertificateBuilder::new(
        OwnName(NAME.parse()?),
        SerialNumber::new(&serial)?,
        Validity::new(
            Time::UtcTime(UtcTime::from_unix_duration(SINCE)?),
            Time::UtcTime(UtcTime::from_unix_duration(UNTIL)?),
        ),
        SubjectPublicKeyInfo::from_key(key.verifying_key())?,
    )?
    .build::<_, DerSignature>(&key)?;
    Ok(DtlsCert {
        certificate: certificate.to_der()?,
        private_key: key.to_pkcs8_der()?.as_bytes().to_vec(),
    })
}

/// A certificate that was issued by whom it names, and says nothing else.
struct OwnName(Name);

impl BuilderProfile for OwnName {
    fn get_issuer(&self, subject: &Name) -> Name {
        subject.clone()
    }

    fn get_subject(&self) -> Name {
        self.0.clone()
    }

    fn build_extensions(
        &self,
        _spk: SubjectPublicKeyInfoRef<'_>,
        _issuer_spk: SubjectPublicKeyInfoRef<'_>,
        _tbs: &TbsCertificate,
    ) -> Result<Vec<Extension>, Error> {
        Ok(Vec::new())
    }
}
