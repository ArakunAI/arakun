//! The keychain's cryptography. `mobile/src/lib/keychain/crypto.ts` does the same on
//! the phone, and `mobile/test/vectors/keychain.json` checks that both agree.
//!
//! A random key seals the keychain with AES-256-GCM. Each device has two P-256
//! key pairs: one signs, one receives the key in an [`seal_envelope`]. The
//! recovery code opens a copy of the key too. Every label names the account
//! and the keychain, so nothing sealed for one opens as another.
//!
//! The scheme is that of Teams' envelopes (`src/arakun_teams/crypto.rs`), with
//! labels of its own.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use p256::elliptic_curve::sec1::ToSec1Point as _;
use ring::signature::KeyPair as _;
use ring::{aead, agreement, hkdf, pbkdf2, rand, signature};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use zeroize::Zeroizing;

use crate::secret::Secret;

/// The first byte of everything sealed here.
const V: u8 = 1;
const PREFIX: &str = "arakun-keychain/v1";
/// An uncompressed SEC1 P-256 point.
const POINT: usize = 65;
const NONCE: usize = 12;
const TAG: usize = 16;
const SIG: usize = 64;
const KEY: usize = 32;
/// A device's or a keychain's id.
const ID: usize = 16;
/// How often the numbers to compare are hashed. They are only 30 digits: a
/// server in the middle that picks keys for both sides would find two that
/// match in about 2^50 tries. This makes each try 2^16 hashes, and still takes
/// a phone about a second.
const COMPARE_ROUNDS: std::num::NonZeroU32 = std::num::NonZeroU32::new(1 << 15).unwrap();

/// The key that seals one generation of a keychain.
pub type Key = Zeroizing<[u8; KEY]>;

/// Something did not open: a wrong key or code, or it was changed on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unopened;

pub(super) fn b64(bytes: impl AsRef<[u8]>) -> String {
    B64.encode(bytes)
}

fn unb64(text: &str) -> Result<Vec<u8>, Unopened> {
    B64.decode(text).map_err(|_| Unopened)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("the OS has random bytes");
    out
}

pub fn new_key() -> Key {
    Zeroizing::new(random())
}

/// A new id for a keychain or a secret: 128 random bits in hex.
pub fn new_id() -> String {
    hex(&random::<ID>())
}

/// Which keychain something is sealed for. Making a new one after the old was
/// deleted starts the generations again, so the id tells the two apart.
#[derive(Clone, Copy, Debug)]
pub struct Of<'a> {
    pub account: u64,
    pub keychain: &'a str,
    pub generation: u64,
}

impl Of<'_> {
    fn label(&self, what: &str, rest: &str) -> String {
        format!(
            "{PREFIX}/{what}|{}|{}|{}|{rest}",
            self.account, self.keychain, self.generation
        )
    }
}

// ---- a device ----------------------------------------------------------------

/// This install's two key pairs. Made once and kept in the keyring.
pub struct Device {
    sig: signature::EcdsaKeyPair,
    sig_pkcs8: Zeroizing<Vec<u8>>,
    enc: p256::SecretKey,
    public: Public,
}

/// What everyone may know of a device. The id is a hash of the keys, so
/// whoever knows the id knows which keys to accept from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Public {
    pub id: String,
    pub sig_pub: String,
    pub enc_pub: String,
}

impl Public {
    /// The device with these keys, if they are the ones `id` stands for.
    pub fn checked(id: &str, sig_pub: &str, enc_pub: &str) -> Result<Public, Unopened> {
        let (sig, enc) = (unb64(sig_pub)?, unb64(enc_pub)?);
        let whole = |p: &[u8]| p.len() == POINT && p[0] == 4;
        if !whole(&sig) || !whole(&enc) || id_of(&sig, &enc) != id {
            return Err(Unopened);
        }
        Ok(Public {
            id: id.to_string(),
            sig_pub: sig_pub.to_string(),
            enc_pub: enc_pub.to_string(),
        })
    }
}

/// The id of the device with these public keys.
pub(super) fn id_for(sig_pub: &str, enc_pub: &str) -> Result<String, Unopened> {
    Ok(id_of(&unb64(sig_pub)?, &unb64(enc_pub)?))
}

fn id_of(sig: &[u8], enc: &[u8]) -> String {
    let digest = sha2::Sha256::new()
        .chain_update(sig)
        .chain_update(enc)
        .finalize();
    hex(&digest[..ID])
}

/// The device as the keyring keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceKeys {
    /// The signing pair as PKCS#8, base64url.
    sig: Secret,
    /// The other private key, 32 bytes, base64url.
    enc: Secret,
}

impl Device {
    pub fn generate() -> Device {
        let doc = signature::EcdsaKeyPair::generate_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &rand::SystemRandom::new(),
        )
        .expect("ring can make a P-256 key");
        // A random 32 bytes is a valid key but for a chance of about 2^-32.
        let enc = loop {
            if let Ok(k) = p256::SecretKey::from_slice(&*new_key()) {
                break k;
            }
        };
        Device::from_parts(doc.as_ref(), enc).expect("keys just made are good")
    }

    fn from_parts(pkcs8: &[u8], enc: p256::SecretKey) -> Result<Device, Unopened> {
        let sig = signature::EcdsaKeyPair::from_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8,
            &rand::SystemRandom::new(),
        )
        .map_err(|_| Unopened)?;
        let sig_pub = sig.public_key().as_ref().to_vec();
        let enc_pub = enc.public_key().to_sec1_point(false);
        Ok(Device {
            public: Public {
                id: id_of(&sig_pub, enc_pub.as_bytes()),
                sig_pub: b64(&sig_pub),
                enc_pub: b64(enc_pub.as_bytes()),
            },
            sig,
            sig_pkcs8: Zeroizing::new(pkcs8.to_vec()),
            enc,
        })
    }

    pub fn keys(&self) -> DeviceKeys {
        DeviceKeys {
            sig: b64(&*self.sig_pkcs8).into(),
            enc: b64(self.enc.to_bytes()).into(),
        }
    }

    pub fn from_keys(keys: &DeviceKeys) -> Result<Device, Unopened> {
        let enc = Zeroizing::new(unb64(keys.enc.expose())?);
        let enc = p256::SecretKey::from_slice(&enc).map_err(|_| Unopened)?;
        Device::from_parts(&Zeroizing::new(unb64(keys.sig.expose())?), enc)
    }

    pub fn public(&self) -> &Public {
        &self.public
    }

    pub fn id(&self) -> &str {
        &self.public.id
    }
}

// ---- envelopes -----------------------------------------------------------------

/// Where an envelope's parts end: version, keychain, sender, one-use public
/// key, nonce, sealed key, signature.
const E_KEYCHAIN: usize = 1 + ID;
const E_FROM: usize = E_KEYCHAIN + ID;
const E_EPH: usize = E_FROM + POINT;
const E_NONCE: usize = E_EPH + NONCE;
const E_CT: usize = E_NONCE + KEY + TAG;
const E_LEN: usize = E_CT + SIG;

fn unhex(id: &str) -> Result<Vec<u8>, Unopened> {
    if id.len() != ID * 2 || !id.is_ascii() {
        return Err(Unopened);
    }
    (0..ID)
        .map(|i| u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).map_err(|_| Unopened))
        .collect()
}

fn hkdf_key(secret: &[u8], salt: &[u8], info: &str) -> aead::LessSafeKey {
    let info = [info.as_bytes()];
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret);
    let okm = prk
        .expand(&info, &aead::AES_256_GCM)
        .expect("32 bytes is in HKDF's range");
    aead::LessSafeKey::new(aead::UnboundKey::from(okm))
}

/// `nonce || ciphertext || tag`, under a new random nonce.
fn seal_with(key: &aead::LessSafeKey, ad: &str, plain: &[u8]) -> Vec<u8> {
    let nonce = random::<NONCE>();
    let mut out = Vec::with_capacity(NONCE + plain.len() + TAG);
    out.extend(nonce);
    out.extend(plain);
    let tag = key
        .seal_in_place_separate_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(ad.as_bytes()),
            &mut out[NONCE..],
        )
        .expect("a keychain is far below AES-GCM's limit");
    out.extend(tag.as_ref());
    out
}

fn open_with(
    key: &aead::LessSafeKey,
    ad: &str,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Unopened> {
    let (nonce, ct) = sealed.split_at_checked(NONCE).ok_or(Unopened)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| Unopened)?;
    let mut buf = Zeroizing::new(ct.to_vec());
    let len = key
        .open_in_place(nonce, aead::Aad::from(ad.as_bytes()), &mut buf)
        .map_err(|_| Unopened)?
        .len();
    buf.truncate(len);
    Ok(buf)
}

fn as_key(bytes: &[u8]) -> Result<Key, Unopened> {
    bytes.try_into().map(Zeroizing::new).map_err(|_| Unopened)
}

/// A key as [`b64`] writes it.
pub(super) fn key_from(text: &str) -> Result<Key, Unopened> {
    as_key(&Zeroizing::new(unb64(text)?))
}

/// Seals `key` to the device `to`, signed by `from`.
pub fn seal_envelope(of: Of, key: &Key, to: &Public, from: &Device) -> Result<String, Unopened> {
    let theirs = unb64(&to.enc_pub)?;
    let rng = rand::SystemRandom::new();
    let eph = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
        .expect("ring can make a key");
    let eph_pub = eph
        .compute_public_key()
        .expect("a fresh key has a public half");
    let info = of.label("envelope", &to.id);
    let sealer = agreement::agree_ephemeral(
        eph,
        &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &theirs),
        |shared| hkdf_key(shared, eph_pub.as_ref(), &info),
    )
    .map_err(|_| Unopened)?;
    let mut out = Vec::with_capacity(E_LEN);
    out.push(V);
    out.extend(unhex(of.keychain)?);
    out.extend(unhex(from.id())?);
    out.extend(eph_pub.as_ref());
    out.extend(seal_with(&sealer, &info, &key[..]));
    let sig = from
        .sig
        .sign(&rng, &signed(&info, &out))
        .expect("signing does not fail");
    out.extend(sig.as_ref());
    Ok(b64(out))
}

/// What an envelope's signature covers: whom it is for, and all before it.
fn signed(info: &str, body: &[u8]) -> Vec<u8> {
    [info.as_bytes(), b"|", body].concat()
}

/// An envelope that has not been opened: which keychain it says it is for and
/// which device sealed it. Neither is true until [`Envelope::open`] says so.
pub struct Envelope {
    bytes: Vec<u8>,
    pub keychain: String,
    pub from: String,
}

impl Envelope {
    pub fn read(text: &str) -> Result<Envelope, Unopened> {
        let bytes = unb64(text)?;
        if bytes.len() != E_LEN || bytes[0] != V {
            return Err(Unopened);
        }
        Ok(Envelope {
            keychain: hex(&bytes[1..E_KEYCHAIN]),
            from: hex(&bytes[E_KEYCHAIN..E_FROM]),
            bytes,
        })
    }

    /// The key in it, if it is for `me` and `from` signed it. The caller
    /// checks that it trusts `from`.
    pub fn open(
        &self,
        account: u64,
        generation: u64,
        me: &Device,
        from: &Public,
    ) -> Result<Key, Unopened> {
        let of = Of {
            account,
            keychain: &self.keychain,
            generation,
        };
        let info = of.label("envelope", me.id());
        if from.id != self.from {
            return Err(Unopened);
        }
        signature::UnparsedPublicKey::new(
            &signature::ECDSA_P256_SHA256_FIXED,
            unb64(&from.sig_pub)?,
        )
        .verify(&signed(&info, &self.bytes[..E_CT]), &self.bytes[E_CT..])
        .map_err(|_| Unopened)?;
        let eph = &self.bytes[E_FROM..E_EPH];
        let theirs = p256::PublicKey::from_sec1_bytes(eph).map_err(|_| Unopened)?;
        let shared = p256::ecdh::diffie_hellman(me.enc.to_nonzero_scalar(), theirs.as_affine());
        let opener = hkdf_key(shared.raw_secret_bytes(), eph, &info);
        as_key(&open_with(&opener, &info, &self.bytes[E_EPH..E_CT])?)
    }
}

// ---- the keychain ------------------------------------------------------------------

/// Seals the keychain as `revision`, the one this save makes.
pub fn seal(of: Of, revision: u64, key: &Key, plain: &[u8]) -> String {
    let ad = of.label("keychain", &revision.to_string());
    let mut out = vec![V];
    out.extend(seal_with(&plain_key(key), &ad, plain));
    b64(out)
}

pub fn open(
    of: Of,
    revision: u64,
    key: &Key,
    sealed: &str,
) -> Result<Zeroizing<Vec<u8>>, Unopened> {
    let ad = of.label("keychain", &revision.to_string());
    match unb64(sealed)?.split_first() {
        Some((&V, rest)) => open_with(&plain_key(key), &ad, rest),
        _ => Err(Unopened),
    }
}

fn plain_key(key: &Key) -> aead::LessSafeKey {
    aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, &key[..]).expect("the key has 32 bytes"),
    )
}

// ---- the recovery code ----------------------------------------------------------------

/// Crockford's base32: no I, L, O or U, so a code copied by hand reads one way.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE: usize = 20;

/// 160 random bits that open a keychain when no approved device is left. It
/// is shown once and never stored. Each generation has its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryCode(Secret);

impl RecoveryCode {
    pub fn generate() -> RecoveryCode {
        RecoveryCode::from_bytes(&Zeroizing::new(random()))
    }

    fn from_bytes(bytes: &[u8; CODE]) -> RecoveryCode {
        let mut text = String::with_capacity(32 + 7);
        for (i, five) in bytes.chunks(5).enumerate() {
            let n = five.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
            for j in 0..8 {
                if j % 4 == 0 && (i, j) != (0, 0) {
                    text.push(' ');
                }
                text.push(ALPHABET[(n >> (35 - 5 * j)) as usize & 31] as char);
            }
        }
        RecoveryCode(text.into())
    }

    /// The code as a person types it: any case, with or without spaces and
    /// dashes, and with O for 0 and I or L for 1.
    pub fn parse(text: &str) -> Option<RecoveryCode> {
        let mut bytes = Zeroizing::new([0u8; CODE]);
        let mut at = 0;
        for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let five = ALPHABET.iter().position(|a| *a as char == c)? as u8;
            for bit in (0..5).rev() {
                *bytes.get_mut(at / 8)? |= (five >> bit & 1) << (7 - at % 8);
                at += 1;
            }
        }
        (at == CODE * 8).then(|| RecoveryCode::from_bytes(&bytes))
    }

    /// Eight groups of four.
    pub fn expose(&self) -> &str {
        self.0.expose()
    }

    fn key(&self, info: &str) -> aead::LessSafeKey {
        let plain: Zeroizing<String> =
            Zeroizing::new(self.expose().chars().filter(|c| *c != ' ').collect());
        hkdf_key(plain.as_bytes(), PREFIX.as_bytes(), info)
    }

    /// Seals the keychain's key to this code.
    pub fn seal(&self, of: Of, key: &Key) -> Result<String, Unopened> {
        let info = of.label("recovery", "");
        let mut out = vec![V];
        out.extend(unhex(of.keychain)?);
        out.extend(seal_with(&self.key(&info), &info, &key[..]));
        Ok(b64(out))
    }

    /// The keychain's id and key. Only who has the code can have sealed them,
    /// so what the key opens needs no other check.
    pub fn open(
        &self,
        account: u64,
        generation: u64,
        sealed: &str,
    ) -> Result<(String, Key), Unopened> {
        let bytes = unb64(sealed)?;
        if bytes.len() < E_KEYCHAIN || bytes[0] != V {
            return Err(Unopened);
        }
        let keychain = hex(&bytes[1..E_KEYCHAIN]);
        let of = Of {
            account,
            keychain: &keychain,
            generation,
        };
        let info = of.label("recovery", "");
        let key = as_key(&open_with(&self.key(&info), &info, &bytes[E_KEYCHAIN..])?)?;
        Ok((keychain, key))
    }
}

/// The numbers a person compares before one device approves another: six
/// groups of five digits. The new device takes them over the approved devices
/// the server told it of, and an approved one over those it knows, so they
/// match only if the server told both the truth.
pub fn compare_numbers(joining: &str, approved: &[String]) -> [String; 6] {
    let mut approved = approved.to_vec();
    approved.sort();
    approved.dedup();
    let what = format!("{joining}|{}", approved.join("|"));
    let mut out = [0u8; 30];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        COMPARE_ROUNDS,
        format!("{PREFIX}/compare").as_bytes(),
        what.as_bytes(),
        &mut out,
    );
    std::array::from_fn(|i| {
        let n = out[i * 5..i * 5 + 5]
            .iter()
            .fold(0u64, |n, b| (n << 8) | u64::from(*b));
        format!("{:05}", n % 100_000)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OF: Of = Of {
        account: 7,
        keychain: "00112233445566778899aabbccddeeff",
        generation: 3,
    };

    #[test]
    fn an_envelope_opens_only_for_its_device_and_place() {
        let (a, b) = (Device::generate(), Device::generate());
        let key = new_key();
        let text = seal_envelope(OF, &key, b.public(), &a).unwrap();
        let e = Envelope::read(&text).unwrap();
        assert_eq!(
            (e.keychain.as_str(), e.from.as_str()),
            (OF.keychain, a.id())
        );
        assert_eq!(e.open(7, 3, &b, a.public()), Ok(key));
        assert_eq!(e.open(8, 3, &b, a.public()), Err(Unopened), "account");
        assert_eq!(e.open(7, 4, &b, a.public()), Err(Unopened), "generation");
        assert_eq!(e.open(7, 3, &a, a.public()), Err(Unopened), "device");
        assert_eq!(e.open(7, 3, &b, b.public()), Err(Unopened), "sender");
        let bytes = unb64(&text).unwrap();
        for at in 0..bytes.len() {
            let mut bytes = bytes.clone();
            bytes[at] ^= 1;
            let opened = Envelope::read(&b64(bytes)).and_then(|e| e.open(7, 3, &b, a.public()));
            assert_eq!(opened, Err(Unopened), "byte {at} changed");
        }
    }

    #[test]
    fn a_keychain_opens_only_as_the_revision_it_was_sealed_as() {
        let key = new_key();
        let sealed = seal(OF, 5, &key, b"secrets");
        assert_eq!(open(OF, 5, &key, &sealed).unwrap().as_slice(), b"secrets");
        assert_eq!(open(OF, 4, &key, &sealed), Err(Unopened));
        let other = Of {
            generation: 4,
            ..OF
        };
        assert_eq!(open(other, 5, &key, &sealed), Err(Unopened));
        assert_eq!(open(OF, 5, &new_key(), &sealed), Err(Unopened));
        for bad in ["", "AQ", "not base64!"] {
            assert_eq!(open(OF, 5, &key, bad), Err(Unopened), "{bad}");
        }
    }

    #[test]
    fn a_device_comes_back_from_the_keyring() {
        let d = Device::generate();
        let text = serde_json::to_string(&d.keys()).unwrap();
        let back = Device::from_keys(&serde_json::from_str(&text).unwrap()).unwrap();
        assert_eq!(back.public(), d.public());
        assert!(!format!("{:?}", d.keys()).contains(&b64(d.enc.to_bytes())));
    }

    #[test]
    fn a_device_id_stands_for_its_keys() {
        let (a, b) = (Device::generate(), Device::generate());
        let (a, b) = (a.public(), b.public());
        assert_eq!(
            Public::checked(&a.id, &a.sig_pub, &a.enc_pub).as_ref(),
            Ok(a)
        );
        assert_eq!(
            Public::checked(&a.id, &a.sig_pub, &b.enc_pub),
            Err(Unopened)
        );
        assert_eq!(Public::checked(&a.id, "", ""), Err(Unopened));
    }

    #[test]
    fn a_recovery_code_reads_as_people_type_it() {
        let code = RecoveryCode::generate();
        let text = code.expose().to_string();
        assert_eq!(text.split(' ').map(str::len).collect::<Vec<_>>(), [4; 8]);
        assert_eq!(RecoveryCode::parse(&text), Some(code.clone()));
        let loose = text.to_lowercase().replace(' ', "-").replace('0', "o");
        assert_eq!(RecoveryCode::parse(&loose.replace('1', "l")), Some(code));
        assert_eq!(RecoveryCode::parse(&text[1..]), None, "one short");
        assert_eq!(RecoveryCode::parse(&format!("{text}0")), None, "one long");
        assert_eq!(RecoveryCode::parse("U"), None);
        assert_eq!(RecoveryCode::parse(""), None);
    }

    #[test]
    fn a_recovery_code_opens_its_own_generation() {
        let (code, key) = (RecoveryCode::generate(), new_key());
        let sealed = code.seal(OF, &key).unwrap();
        assert_eq!(code.open(7, 3, &sealed), Ok((OF.keychain.to_string(), key)));
        assert_eq!(code.open(7, 4, &sealed), Err(Unopened));
        assert_eq!(code.open(8, 3, &sealed), Err(Unopened));
        assert_eq!(RecoveryCode::generate().open(7, 3, &sealed), Err(Unopened));
        assert_eq!(code.open(7, 3, "AQ"), Err(Unopened));
    }

    #[test]
    fn the_numbers_cover_every_device() {
        let ids = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let numbers = compare_numbers("c", &ids(&["a", "b"]));
        assert!(numbers.iter().all(|n| n.len() == 5));
        assert_eq!(numbers, compare_numbers("c", &ids(&["b", "a", "b"])));
        assert_ne!(numbers, compare_numbers("c", &ids(&["a"])));
        assert_ne!(numbers, compare_numbers("d", &ids(&["a", "b"])));
    }

    /// What the phone's `mobile/src/lib/keychain/crypto.ts` is checked against:
    /// `WRITE_VECTORS=1 cargo test -p arakun-core keychain::crypto::tests::vectors`
    /// writes it, and the plain run checks that this side still opens it.
    const VECTORS: &str = "../mobile/test/vectors/keychain.json";

    #[test]
    fn vectors() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(VECTORS);
        if std::env::var_os("WRITE_VECTORS").is_some() {
            let (a, b, key) = (Device::generate(), Device::generate(), new_key());
            let code = RecoveryCode::generate();
            let plain = r#"{"secrets":[],"devices":[],"environments":["lumen"]}"#;
            let v = serde_json::json!({
                "note": "Written by core/src/keychain/crypto.rs; every key in it was made for it.",
                "account": OF.account,
                "keychain": OF.keychain,
                "generation": OF.generation,
                "revision": 5,
                "key": b64(&key[..]),
                "from": {"id": a.id(), "sig_pub": a.public().sig_pub, "enc_pub": a.public().enc_pub},
                "to": {"id": b.id(), "sig_pub": b.public().sig_pub, "enc_pub": b.public().enc_pub},
                "to_enc": b.keys().enc.expose(),
                "envelope": seal_envelope(OF, &key, b.public(), &a).unwrap(),
                "plain": plain,
                "sealed": seal(OF, 5, &key, plain.as_bytes()),
                "code": code.expose(),
                "recovery": code.seal(OF, &key).unwrap(),
                "numbers": compare_numbers(b.id(), &[a.id().to_string(), "00".repeat(16)]),
            });
            let text = serde_json::to_string_pretty(&v).unwrap() + "\n";
            std::fs::write(&path, text).unwrap();
            return;
        }
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let text = |name: &str| v[name].as_str().unwrap();
        let public = |name: &str| {
            let field = |f: &str| v[name][f].as_str().unwrap();
            Public::checked(field("id"), field("sig_pub"), field("enc_pub")).unwrap()
        };
        let key = key_from(text("key")).unwrap();
        let to = Device {
            enc: p256::SecretKey::from_slice(&unb64(text("to_enc")).unwrap()).unwrap(),
            public: public("to"),
            // Only the receiving half is in the file.
            ..Device::generate()
        };
        let e = Envelope::read(text("envelope")).unwrap();
        assert_eq!(e.open(7, 3, &to, &public("from")), Ok(key.clone()));
        let plain = open(OF, 5, &key, text("sealed")).unwrap();
        assert_eq!(plain.as_slice(), text("plain").as_bytes());
        let code = RecoveryCode::parse(text("code")).unwrap();
        assert_eq!(
            code.open(7, 3, text("recovery")),
            Ok((OF.keychain.to_string(), key))
        );
        let approved = [public("from").id, "00".repeat(16)];
        assert_eq!(
            serde_json::json!(compare_numbers(to.id(), &approved)),
            v["numbers"]
        );
    }
}
