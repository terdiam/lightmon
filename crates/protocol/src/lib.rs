//! Payload types and the HPKE (RFC 9180) envelope shared by agent and server.
//!
//! Request:  `version | key_id | sender_pk(32) | encapped_key(32) | ciphertext`
//! Response: `nonce(12) | ciphertext`, keyed by an HPKE export of the request.

use std::{collections::BTreeMap, io::Read};

use aes_gcm::{Aes256Gcm, KeyInit, aead::Aead as _};
use hpke::{
    Deserializable, Kem as _, OpModeR, OpModeS, Serializable, aead::AesGcm256, kdf::HkdfSha256,
    kem::X25519HkdfSha256 as Kem,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub mod check;
pub mod state;
pub mod version;

const VERSION: u8 = 1;
// shortcut: one server key, add a key ring here when rotation is built.
const KEY_ID: u8 = 1;
const HEADER: usize = 2 + 32;
const ENCAPPED: usize = 32;
const MAX_PLAINTEXT: u64 = 8 * 1024 * 1024;

pub const ENROLL_PATH: &str = "/api/agent/enroll";
pub const INGEST_PATH: &str = "/api/agent/ingest";
pub const WEB_PATH: &str = "/api/web";

#[derive(Serialize, Deserialize, Debug)]
pub struct EnrollRequest {
    pub sent_at_us: i64,
    pub token: String,
    pub hostname: String,
    pub os: String,
    pub kernel: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct IngestRequest {
    /// Strictly increasing per agent; the server rejects replays with it.
    pub sent_at_us: i64,
    pub samples: Vec<Sample>,
    #[serde(default)]
    pub logs: Vec<LogLine>,
    #[serde(default)]
    pub state: state::State,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LogLine {
    pub t_ms: i64,
    /// The service, file or container it came from.
    pub source: String,
    /// As in syslog: 0 is an emergency, 3 an error, 4 a warning, 6 information, 7 debug.
    pub level: u8,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Sample {
    pub t_ms: i64,
    pub name: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub value: f64,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Ack {
    /// What this host should check, all of it. `None`: the server did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<check::Target>>,
}

#[derive(Debug)]
pub struct Error(pub &'static str);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}

#[derive(Clone)]
pub struct Keypair {
    secret: <Kem as hpke::Kem>::PrivateKey,
    public: [u8; 32],
}

impl Keypair {
    pub fn generate() -> Self {
        let (secret, _) = Kem::gen_keypair();
        Self::from_secret(&secret.to_bytes()).expect("fresh key")
    }

    pub fn from_secret(bytes: &[u8]) -> Result<Self, Error> {
        let secret = <Kem as hpke::Kem>::PrivateKey::from_bytes(bytes)
            .map_err(|_| Error("bad private key"))?;
        let public = Kem::sk_to_pk(&secret).to_bytes().into();
        Ok(Self { secret, public })
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.secret.to_bytes().into()
    }

    pub fn public(&self) -> [u8; 32] {
        self.public
    }
}

pub struct ResponseKey([u8; 32]);

impl ResponseKey {
    pub fn seal<T: Serialize>(&self, value: &T) -> Result<Vec<u8>, Error> {
        let nonce: [u8; 12] = rand::random();
        let plain = serde_json::to_vec(value).map_err(|_| Error("encode"))?;
        let sealed = Aes256Gcm::new(&self.0.into())
            .encrypt(&nonce.into(), plain.as_slice())
            .map_err(|_| Error("encrypt"))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn open<T: DeserializeOwned>(&self, wire: &[u8]) -> Result<T, Error> {
        let (nonce, sealed) = wire
            .split_first_chunk::<12>()
            .ok_or(Error("short response"))?;
        let plain = Aes256Gcm::new(&self.0.into())
            .decrypt(&(*nonce).into(), sealed)
            .map_err(|_| Error("decrypt"))?;
        serde_json::from_slice(&plain).map_err(|_| Error("decode"))
    }
}

/// `endpoint` binds the ciphertext to one route, so it cannot be moved to another.
pub fn seal_request<T: Serialize>(
    server_pk: &[u8; 32],
    sender: &Keypair,
    endpoint: &str,
    value: &T,
) -> Result<(Vec<u8>, ResponseKey), Error> {
    let server_pk = <Kem as hpke::Kem>::PublicKey::from_bytes(server_pk)
        .map_err(|_| Error("bad server key"))?;
    let sender_pk = <Kem as hpke::Kem>::PublicKey::from_bytes(&sender.public)
        .map_err(|_| Error("bad sender key"))?;
    let mode = OpModeS::Auth((sender.secret.clone(), sender_pk));
    let (encapped, mut ctx) =
        hpke::setup_sender::<AesGcm256, HkdfSha256, Kem>(&mode, &server_pk, endpoint.as_bytes())
            .map_err(|_| Error("encapsulate"))?;

    let mut wire = vec![VERSION, KEY_ID];
    wire.extend_from_slice(&sender.public);
    let json = serde_json::to_vec(value).map_err(|_| Error("encode"))?;
    let packed = zstd::encode_all(json.as_slice(), 3).map_err(|_| Error("compress"))?;
    let sealed = ctx.seal(&packed, &wire).map_err(|_| Error("encrypt"))?;
    wire.extend_from_slice(&encapped.to_bytes());
    wire.extend_from_slice(&sealed);

    let mut key = [0; 32];
    ctx.export(b"lightmon response", &mut key)
        .map_err(|_| Error("export"))?;
    Ok((wire, ResponseKey(key)))
}

/// Returns the authenticated sender public key with the decoded request. The
/// caller still decides whether that key is allowed.
pub fn open_request<T: DeserializeOwned>(
    server: &Keypair,
    endpoint: &str,
    wire: &[u8],
) -> Result<([u8; 32], T, ResponseKey), Error> {
    if wire.len() < HEADER + ENCAPPED || wire[0] != VERSION || wire[1] != KEY_ID {
        return Err(Error("bad envelope"));
    }
    let (header, rest) = wire.split_at(HEADER);
    let (encapped, sealed) = rest.split_at(ENCAPPED);
    let sender: [u8; 32] = header[2..].try_into().expect("header length");
    let sender_pk =
        <Kem as hpke::Kem>::PublicKey::from_bytes(&sender).map_err(|_| Error("bad sender key"))?;
    let encapped =
        <Kem as hpke::Kem>::EncappedKey::from_bytes(encapped).map_err(|_| Error("bad envelope"))?;
    let mut ctx = hpke::setup_receiver::<AesGcm256, HkdfSha256, Kem>(
        &OpModeR::Auth(sender_pk),
        &server.secret,
        &encapped,
        endpoint.as_bytes(),
    )
    .map_err(|_| Error("decapsulate"))?;
    let packed = ctx.open(sealed, header).map_err(|_| Error("decrypt"))?;

    let mut json = Vec::new();
    zstd::Decoder::new(packed.as_slice())
        .map_err(|_| Error("decompress"))?
        .take(MAX_PLAINTEXT + 1)
        .read_to_end(&mut json)
        .map_err(|_| Error("decompress"))?;
    if json.len() as u64 > MAX_PLAINTEXT {
        return Err(Error("payload too large"));
    }
    let value = serde_json::from_slice(&json).map_err(|_| Error("decode"))?;

    let mut key = [0; 32];
    ctx.export(b"lightmon response", &mut key)
        .map_err(|_| Error("export"))?;
    Ok((sender, value, ResponseKey(key)))
}

/// Browser request: `version | key_id | encapped_key(32) | ciphertext`, HPKE base
/// mode (the browser holds no key; the session cookie says who it is). Body is
/// plain JSON. The encapsulated key is returned for replay detection.
pub fn open_web<T: DeserializeOwned>(
    server: &Keypair,
    wire: &[u8],
) -> Result<([u8; 32], T, ResponseKey), Error> {
    if wire.len() < 2 + ENCAPPED || wire[0] != VERSION || wire[1] != KEY_ID {
        return Err(Error("bad envelope"));
    }
    let (header, rest) = wire.split_at(2);
    let (encapped_bytes, sealed) = rest.split_at(ENCAPPED);
    let encapped = <Kem as hpke::Kem>::EncappedKey::from_bytes(encapped_bytes)
        .map_err(|_| Error("bad envelope"))?;
    let mut ctx = hpke::setup_receiver::<AesGcm256, HkdfSha256, Kem>(
        &OpModeR::Base,
        &server.secret,
        &encapped,
        WEB_PATH.as_bytes(),
    )
    .map_err(|_| Error("decapsulate"))?;
    let plain = ctx.open(sealed, header).map_err(|_| Error("decrypt"))?;
    let value = serde_json::from_slice(&plain).map_err(|_| Error("decode"))?;
    let mut key = [0; 32];
    ctx.export(b"lightmon response", &mut key)
        .map_err(|_| Error("export"))?;
    let id = encapped_bytes.try_into().expect("split length");
    Ok((id, value, ResponseKey(key)))
}

/// What the browser does, for tests.
pub fn seal_web<T: Serialize>(
    server_pk: &[u8; 32],
    value: &T,
) -> Result<(Vec<u8>, ResponseKey), Error> {
    let server_pk = <Kem as hpke::Kem>::PublicKey::from_bytes(server_pk)
        .map_err(|_| Error("bad server key"))?;
    let (encapped, mut ctx) = hpke::setup_sender::<AesGcm256, HkdfSha256, Kem>(
        &OpModeS::Base,
        &server_pk,
        WEB_PATH.as_bytes(),
    )
    .map_err(|_| Error("encapsulate"))?;
    let plain = serde_json::to_vec(value).map_err(|_| Error("encode"))?;
    let mut wire = vec![VERSION, KEY_ID];
    let sealed = ctx.seal(&plain, &wire).map_err(|_| Error("encrypt"))?;
    wire.extend_from_slice(&encapped.to_bytes());
    wire.extend_from_slice(&sealed);
    let mut key = [0; 32];
    ctx.export(b"lightmon response", &mut key)
        .map_err(|_| Error("export"))?;
    Ok((wire, ResponseKey(key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> IngestRequest {
        IngestRequest {
            sent_at_us: 1,
            samples: vec![Sample {
                t_ms: 1,
                name: "very_secret_metric".into(),
                labels: Default::default(),
                value: 1.5,
            }],
            logs: Vec::new(),
            state: Default::default(),
        }
    }

    #[test]
    fn roundtrip_hides_plaintext() {
        let (server, agent) = (Keypair::generate(), Keypair::generate());
        let (wire, key) = seal_request(&server.public(), &agent, INGEST_PATH, &request()).unwrap();
        assert!(!wire.windows(11).any(|w| w == b"very_secret"));

        let (sender, got, reply) =
            open_request::<IngestRequest>(&server, INGEST_PATH, &wire).unwrap();
        assert_eq!(sender, agent.public());
        assert_eq!(got.samples[0].name, "very_secret_metric");
        key.open::<Ack>(&reply.seal(&Ack::default()).unwrap())
            .unwrap();
    }

    #[test]
    fn rejects_wrong_key_route_sender_and_tampering() {
        let (server, agent) = (Keypair::generate(), Keypair::generate());
        let (wire, _) = seal_request(&server.public(), &agent, INGEST_PATH, &request()).unwrap();
        let open = |server: &Keypair, path, wire: &[u8]| {
            open_request::<IngestRequest>(server, path, wire).is_ok()
        };

        assert!(!open(&Keypair::generate(), INGEST_PATH, &wire));
        assert!(!open(&server, ENROLL_PATH, &wire));

        let mut spoofed = wire.clone();
        spoofed[2..HEADER].copy_from_slice(&Keypair::generate().public());
        assert!(!open(&server, INGEST_PATH, &spoofed));

        let mut tampered = wire.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(!open(&server, INGEST_PATH, &tampered));
        assert!(!open(&server, INGEST_PATH, &wire[..40]));
    }
}
