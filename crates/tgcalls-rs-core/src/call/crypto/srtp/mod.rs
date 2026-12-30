//! The ciphers of WebRTC's sound and video packets: AES in counter mode, whose packets are
//! authenticated apart from it, and AES-GCM.

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes256};
use aes_gcm::aead::AeadInOut;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::inout::InOutBuf;
use aes_gcm::{Aes128Gcm, Aes256Gcm};
use ctr::cipher::{InnerIvInit, StreamCipher};
use ctr::{Ctr128BE, CtrCore};
use str0m::crypto::{
    AeadAes128GcmCipher, AeadAes256GcmCipher, Aes128CmSha1_80Cipher, CryptoError, SrtpProvider,
    SupportedAeadAes128Gcm, SupportedAeadAes256Gcm, SupportedAes128CmSha1_80,
};

#[cfg(test)]
mod tests;

const TAG_LEN: usize = 16;

/// Makes the ciphers, and the keys of a direction from the keys of the handshake.
#[derive(Debug)]
pub(in crate::call) struct Srtp;

impl SrtpProvider for Srtp {
    fn aes_128_cm_sha1_80(&self) -> &'static dyn SupportedAes128CmSha1_80 {
        &Self
    }

    fn aead_aes_128_gcm(&self) -> &'static dyn SupportedAeadAes128Gcm {
        &Self
    }

    fn aead_aes_256_gcm(&self) -> &'static dyn SupportedAeadAes256Gcm {
        &Self
    }

    fn srtp_aes_128_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        encrypt_block::<Aes128>(key, input, output);
    }

    fn srtp_aes_256_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        encrypt_block::<Aes256>(key, input, output);
    }
}

/// Encrypts the first block of `output`. `str0m` has room for a second one, of padding, and
/// doesn't look at it.
fn encrypt_block<C: BlockCipherEncrypt + KeyInit>(key: &[u8], input: &[u8], output: &mut [u8]) {
    let cipher = C::new_from_slice(key).expect("a master key is as long as the cipher's");
    let input = input.try_into().expect("a round's input is one block");
    let output = output.get_mut(..C::block_size());
    let output = output.expect("there is room for a round's output");
    let output = output.try_into().expect("it is as long as a block");
    cipher.encrypt_block_b2b(input, output);
}

impl SupportedAes128CmSha1_80 for Srtp {
    fn create_cipher(&self, key: [u8; 16], _encrypt: bool) -> Box<dyn Aes128CmSha1_80Cipher> {
        Box::new(Counter(Aes128::new(&key.into())))
    }
}

impl SupportedAeadAes128Gcm for Srtp {
    fn create_cipher(&self, key: [u8; 16], _encrypt: bool) -> Box<dyn AeadAes128GcmCipher> {
        Box::new(Gcm(Aes128Gcm::new(&key.into())))
    }
}

impl SupportedAeadAes256Gcm for Srtp {
    fn create_cipher(&self, key: [u8; 32], _encrypt: bool) -> Box<dyn AeadAes256GcmCipher> {
        Box::new(Gcm(Aes256Gcm::new(&key.into())))
    }
}

struct Counter(Aes128);

impl std::fmt::Debug for Counter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Counter").finish_non_exhaustive()
    }
}

impl Aes128CmSha1_80Cipher for Counter {
    fn encrypt(
        &mut self,
        iv: &[u8; 16],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        let packet = both(input, output)?;
        let core = CtrCore::inner_iv_init(self.0.clone(), iv.into());
        Ctr128BE::from_core(core)
            .try_apply_keystream_inout(packet)
            .map_err(|e| failed(&e))
    }

    fn decrypt(
        &mut self,
        iv: &[u8; 16],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        self.encrypt(iv, input, output)
    }
}

struct Gcm<C>(C);

impl<C> std::fmt::Debug for Gcm<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gcm").finish_non_exhaustive()
    }
}

impl<C: AeadInOut<NonceSize = U12, TagSize = U16>> Gcm<C> {
    /// Fills `output` with the packet and its tag.
    fn seal(
        &self,
        iv: &[u8; 12],
        header: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        let room = output.get_mut(..input.len() + TAG_LEN);
        let (output, tag) = room
            .and_then(<[u8]>::split_last_chunk_mut::<TAG_LEN>)
            .ok_or_else(no_room)?;
        let sealed = self
            .0
            .encrypt_inout_detached(iv.into(), header, both(input, output)?);
        *tag = sealed.map_err(|e| failed(&e))?.into();
        Ok(())
    }

    /// Fills `output` with what was sealed, if it is what the peer sent. Otherwise nothing is
    /// written.
    fn open(
        &self,
        iv: &[u8; 12],
        header: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        let (input, tag) = input
            .split_last_chunk::<TAG_LEN>()
            .ok_or_else(|| CryptoError::Other("the packet is shorter than its tag".into()))?;
        let joined;
        let header = match header {
            [header] => *header,
            parts => {
                joined = parts.concat();
                &joined
            }
        };
        let packet = both(input, output)?;
        self.0
            .decrypt_inout_detached(iv.into(), header, packet, tag.into())
            .map_err(|e| failed(&e))?;
        Ok(input.len())
    }
}

impl AeadAes128GcmCipher for Gcm<Aes128Gcm> {
    fn encrypt(
        &mut self,
        iv: &[u8; 12],
        aad: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        self.seal(iv, aad, input, output)
    }

    fn decrypt(
        &mut self,
        iv: &[u8; 12],
        aads: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        self.open(iv, aads, input, output)
    }
}

impl AeadAes256GcmCipher for Gcm<Aes256Gcm> {
    fn encrypt(
        &mut self,
        iv: &[u8; 12],
        aad: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        self.seal(iv, aad, input, output)
    }

    fn decrypt(
        &mut self,
        iv: &[u8; 12],
        aads: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        self.open(iv, aads, input, output)
    }
}

/// What to read, and as much room to write it.
fn both<'i, 'o>(
    input: &'i [u8],
    output: &'o mut [u8],
) -> Result<InOutBuf<'i, 'o, u8>, CryptoError> {
    let output = output.get_mut(..input.len()).ok_or_else(no_room)?;
    InOutBuf::new(input, output).map_err(|_| no_room())
}

fn no_room() -> CryptoError {
    CryptoError::Other("the packet has too little room".into())
}

fn failed(reason: &impl std::fmt::Display) -> CryptoError {
    CryptoError::Other(reason.to_string())
}
