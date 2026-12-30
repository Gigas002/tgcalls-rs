//! Cryptography that does nothing, for when something else encrypts what WebRTC sends: a
//! handshake that is over at once, and a cipher that leaves everything readable.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use str0m::crypto::dtls::{
    DtlsCert, DtlsImplError, DtlsInstance, DtlsOutput, DtlsProvider, DtlsVersion, KeyingMaterial,
    ProtocolVersion, SrtpProfile,
};
use str0m::crypto::{
    AeadAes128GcmCipher, CryptoError, CryptoProvider, SrtpProvider, SupportedAeadAes128Gcm,
    SupportedAeadAes256Gcm, SupportedAes128CmSha1_80, from_feature_flags,
};

#[cfg(test)]
mod tests;

/// What stands before the data channel's packets.
pub(super) const DATA_MARK: [u8; 4] = [0xdc; 4];
/// What stands in place of the mark's first byte in a packet for WebRTC: a record of data.
pub(super) const RECORD: u8 = 23;
/// The room the cipher makes after every packet.
pub(super) const TAG_LEN: usize = 16;
/// Two keys and two salts, which nothing uses.
const KEYS: [u8; 56] = [0; 56];
/// Nothing is ever due.
const NEVER: Duration = Duration::from_secs(24 * 60 * 60);
/// The most packets either way that wait to be taken.
const MAX_WAITING: usize = 256;

/// Only for a WebRTC all of whose packets are encrypted afterwards.
pub(super) fn crypto() -> CryptoProvider {
    CryptoProvider {
        dtls_provider: &Bare,
        srtp_provider: &Bare,
        ..from_feature_flags()
    }
}

#[derive(Debug)]
struct Bare;

impl DtlsProvider for Bare {
    fn generate_certificate(&self) -> Option<DtlsCert> {
        // The peer is told of one, and doesn't ask for it.
        from_feature_flags().dtls_provider.generate_certificate()
    }

    fn new_dtls(
        &self,
        _certificate: &DtlsCert,
        now: Instant,
        _version: DtlsVersion,
        _mtu: Option<usize>,
    ) -> Result<Box<dyn DtlsInstance>, CryptoError> {
        Ok(Box::new(NoHandshake {
            now,
            active: false,
            news: VecDeque::from([News::Keys, News::Connected]),
        }))
    }
}

/// The handshake that is over at once. Then it carries the data channel's packets.
struct NoHandshake {
    now: Instant,
    active: bool,
    news: VecDeque<News>,
}

enum News {
    Keys,
    Connected,
    Sent(Vec<u8>),
    Received(Vec<u8>),
}

impl NoHandshake {
    fn add(&mut self, news: News) -> bool {
        let fits = self.news.len() < MAX_WAITING;
        if fits {
            self.news.push_back(news);
        }
        fits
    }
}

impl std::fmt::Debug for NoHandshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoHandshake").finish_non_exhaustive()
    }
}

impl DtlsInstance for NoHandshake {
    fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn handle_packet(&mut self, packet: &[u8]) -> Result<(), DtlsImplError> {
        if let Some((_, data)) = packet.split_first_chunk::<{ DATA_MARK.len() }>() {
            self.add(News::Received(data.to_vec()));
        }
        Ok(())
    }

    fn poll_output<'a>(&mut self, buf: &'a mut [u8]) -> DtlsOutput<'a> {
        while let Some(news) = self.news.pop_front() {
            let bytes = match &news {
                News::Keys => {
                    let keys = KeyingMaterial::new(&KEYS);
                    return DtlsOutput::KeyingMaterial(keys, SrtpProfile::AEAD_AES_128_GCM);
                }
                News::Connected => return DtlsOutput::Connected,
                News::Sent(bytes) | News::Received(bytes) => bytes,
            };
            // No packet is as large as the buffer.
            if let Some(room) = buf.get_mut(..bytes.len()) {
                room.copy_from_slice(bytes);
                let bytes = &buf[..bytes.len()];
                return match news {
                    News::Sent(_) => DtlsOutput::Packet(bytes),
                    _ => DtlsOutput::ApplicationData(bytes),
                };
            }
        }
        DtlsOutput::Timeout(self.now + NEVER)
    }

    fn handle_timeout(&mut self, now: Instant) -> Result<(), DtlsImplError> {
        self.now = now;
        Ok(())
    }

    fn send_application_data(&mut self, data: &[u8]) -> Result<usize, DtlsImplError> {
        let packet = [&DATA_MARK, data].concat();
        Ok(if self.add(News::Sent(packet)) {
            data.len()
        } else {
            0
        })
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn protocol_version(&self) -> Option<ProtocolVersion> {
        None
    }

    fn close(&mut self) -> Result<(), DtlsImplError> {
        Ok(())
    }
}

impl SrtpProvider for Bare {
    fn aes_128_cm_sha1_80(&self) -> &'static dyn SupportedAes128CmSha1_80 {
        from_feature_flags().srtp_provider.aes_128_cm_sha1_80()
    }

    fn aead_aes_128_gcm(&self) -> &'static dyn SupportedAeadAes128Gcm {
        &Self
    }

    fn aead_aes_256_gcm(&self) -> &'static dyn SupportedAeadAes256Gcm {
        from_feature_flags().srtp_provider.aead_aes_256_gcm()
    }

    fn srtp_aes_128_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        let provider = from_feature_flags().srtp_provider;
        provider.srtp_aes_128_ecb_round(key, input, output);
    }

    fn srtp_aes_256_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        let provider = from_feature_flags().srtp_provider;
        provider.srtp_aes_256_ecb_round(key, input, output);
    }
}

impl SupportedAeadAes128Gcm for Bare {
    fn create_cipher(&self, _key: [u8; 16], _encrypt: bool) -> Box<dyn AeadAes128GcmCipher> {
        Box::new(Self)
    }
}

impl AeadAes128GcmCipher for Bare {
    fn encrypt(
        &mut self,
        _iv: &[u8; 12],
        _aad: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        copy(input, output).map(|_| ())
    }

    fn decrypt(
        &mut self,
        _iv: &[u8; 12],
        _aads: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        let content = input.split_last_chunk::<TAG_LEN>();
        copy(content.map_or(&[], |(content, _)| content), output)
    }
}

fn copy(input: &[u8], output: &mut [u8]) -> Result<usize, CryptoError> {
    let Some(room) = output.get_mut(..input.len()) else {
        return Err(CryptoError::Other("the packet has too little room".into()));
    };
    room.copy_from_slice(input);
    Ok(input.len())
}
