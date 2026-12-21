use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use super::{SecretStore, SecretStoreError};

const MAGIC: &[u8; 8] = b"PERRYSF1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = MAGIC.len() + 12 + SALT_LEN;

/// Argon2id cost for a new secrets file. Existing files keep the cost they
/// were written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfCost {
    pub memory_kib: u32,
    pub iterations: u32,
}

impl Default for KdfCost {
    fn default() -> Self {
        Self { memory_kib: 64 * 1024, iterations: 3 }
    }
}

impl KdfCost {
    /// OWASP's Argon2id floor: 19 MiB, two passes.
    pub const MINIMUM: Self = Self { memory_kib: 19 * 1024, iterations: 2 };
    /// The most a file may ask for: 1 GiB, ten passes. A file asking for more is refused
    /// unread, so a crafted header cannot make `open` allocate without bound.
    pub const MAXIMUM: Self = Self { memory_kib: 1024 * 1024, iterations: 10 };

    /// Whether the cost lies within [`Self::MINIMUM`] and [`Self::MAXIMUM`].
    pub fn is_allowed(&self) -> bool {
        (Self::MINIMUM.memory_kib..=Self::MAXIMUM.memory_kib).contains(&self.memory_kib)
            && (Self::MINIMUM.iterations..=Self::MAXIMUM.iterations).contains(&self.iterations)
    }
}

type Items = BTreeMap<(String, String), Vec<u8>>;

/// Secrets in one file, encrypted with a key derived from a passphrase the
/// user supplies. This is the explicit opt-in fallback for a Linux session
/// with no Secret Service; nothing creates it on its own.
///
/// The file holds a header (format tag, Argon2id cost, 16-byte salt), a
/// 24-byte nonce, and every item sealed with XChaCha20-Poly1305 under the
/// header as associated data. Each save rewrites the whole file with a new
/// nonce, atomically, with mode 0600 on Unix.
///
/// Readable after first unlock: the store is readable once the user has typed
/// the passphrase in this process, and never before, which is stricter than
/// `kSecAttrAccessibleAfterFirstUnlock`.
pub struct EncryptedFileSecretStore {
    path: PathBuf,
    header: [u8; HEADER_LEN],
    cipher: XChaCha20Poly1305,
    lock: Mutex<()>,
}

impl std::fmt::Debug for EncryptedFileSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedFileSecretStore").field("path", &self.path).finish_non_exhaustive()
    }
}

fn error(status: i32) -> SecretStoreError {
    SecretStoreError::new(status)
}

fn io_status(_: io::Error) -> SecretStoreError {
    error(SecretStoreError::IO)
}

fn derive(passphrase: &[u8], salt: &[u8], cost: KdfCost) -> Result<XChaCha20Poly1305, SecretStoreError> {
    let params =
        Params::new(cost.memory_kib, cost.iterations, 1, Some(32)).map_err(|_| error(SecretStoreError::PARAM))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase, salt, &mut key)
        .map_err(|_| error(SecretStoreError::PARAM))?;
    XChaCha20Poly1305::new_from_slice(&key).map_err(|_| error(SecretStoreError::INTERNAL))
}

fn read_u32(bytes: &[u8], offset: &mut usize) -> Option<u32> {
    let value = u32::from_le_bytes(bytes.get(*offset..*offset + 4)?.try_into().ok()?);
    *offset += 4;
    Some(value)
}

fn read_chunk<'a>(bytes: &'a [u8], offset: &mut usize) -> Option<&'a [u8]> {
    let len = read_u32(bytes, offset)? as usize;
    let chunk = bytes.get(*offset..offset.checked_add(len)?)?;
    *offset += len;
    Some(chunk)
}

fn push_chunk(out: &mut Vec<u8>, chunk: &[u8]) {
    out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(chunk);
}

fn encode(items: &Items) -> Vec<u8> {
    let mut out = (items.len() as u32).to_le_bytes().to_vec();
    for ((service, account), secret) in items {
        push_chunk(&mut out, service.as_bytes());
        push_chunk(&mut out, account.as_bytes());
        push_chunk(&mut out, secret);
    }
    out
}

fn decode(bytes: &[u8]) -> Option<Items> {
    let mut offset = 0;
    let count = read_u32(bytes, &mut offset)?;
    let mut items = Items::new();
    for _ in 0..count {
        let service = String::from_utf8(read_chunk(bytes, &mut offset)?.to_vec()).ok()?;
        let account = String::from_utf8(read_chunk(bytes, &mut offset)?.to_vec()).ok()?;
        let secret = read_chunk(bytes, &mut offset)?.to_vec();
        items.insert((service, account), secret);
    }
    (offset == bytes.len()).then_some(items)
}

fn parse_header(file: &[u8]) -> Option<([u8; HEADER_LEN], KdfCost)> {
    let header: [u8; HEADER_LEN] = file.get(..HEADER_LEN)?.try_into().ok()?;
    if &header[..MAGIC.len()] != MAGIC {
        return None;
    }
    let mut offset = MAGIC.len();
    let memory_kib = read_u32(&header, &mut offset)?;
    let iterations = read_u32(&header, &mut offset)?;
    let parallelism = read_u32(&header, &mut offset)?;
    let cost = KdfCost { memory_kib, iterations };
    (parallelism == 1 && cost.is_allowed()).then_some((header, cost))
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let temp = path.with_file_name(format!(".{}.tmp-{}", name.to_string_lossy(), uuid::Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = (|| {
        let mut file = options.open(&temp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

impl EncryptedFileSecretStore {
    /// Opens the file at `path` with `passphrase`, or prepares a new one there
    /// that the first save creates. A wrong passphrase returns
    /// [`SecretStoreError::AUTH_FAILED`]; a file that is not a Perry secrets
    /// file returns [`SecretStoreError::DECODE`].
    pub fn open(path: impl Into<PathBuf>, passphrase: &str) -> Result<Self, SecretStoreError> {
        Self::open_with_cost(path, passphrase, KdfCost::default())
    }

    /// [`Self::open`], with the Argon2id cost used if the file is new. A cost outside
    /// [`KdfCost::MINIMUM`] and [`KdfCost::MAXIMUM`] returns [`SecretStoreError::PARAM`]; a file
    /// whose header asks for such a cost returns [`SecretStoreError::DECODE`].
    pub fn open_with_cost(path: impl Into<PathBuf>, passphrase: &str, cost: KdfCost) -> Result<Self, SecretStoreError> {
        if !cost.is_allowed() {
            return Err(error(SecretStoreError::PARAM));
        }
        let path = path.into();
        match fs::read(&path) {
            Ok(file) => {
                let (header, cost) = parse_header(&file).ok_or(error(SecretStoreError::DECODE))?;
                let cipher = derive(passphrase.as_bytes(), &header[HEADER_LEN - SALT_LEN..], cost)?;
                let store = Self { path, header, cipher, lock: Mutex::new(()) };
                store.decrypt(&file)?;
                Ok(store)
            }
            Err(read_error) if read_error.kind() == io::ErrorKind::NotFound => {
                let mut header = [0u8; HEADER_LEN];
                header[..MAGIC.len()].copy_from_slice(MAGIC);
                header[8..12].copy_from_slice(&cost.memory_kib.to_le_bytes());
                header[12..16].copy_from_slice(&cost.iterations.to_le_bytes());
                header[16..20].copy_from_slice(&1u32.to_le_bytes());
                getrandom::fill(&mut header[HEADER_LEN - SALT_LEN..]).map_err(|_| error(SecretStoreError::INTERNAL))?;
                let cipher = derive(passphrase.as_bytes(), &header[HEADER_LEN - SALT_LEN..], cost)?;
                Ok(Self { path, header, cipher, lock: Mutex::new(()) })
            }
            Err(read_error) => Err(io_status(read_error)),
        }
    }

    fn decrypt(&self, file: &[u8]) -> Result<Items, SecretStoreError> {
        if file.get(..HEADER_LEN) != Some(&self.header[..]) {
            return Err(error(SecretStoreError::AUTH_FAILED));
        }
        let nonce = file.get(HEADER_LEN..HEADER_LEN + NONCE_LEN).ok_or(error(SecretStoreError::DECODE))?;
        let sealed = &file[HEADER_LEN + NONCE_LEN..];
        let plain = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: &self.header })
            .map_err(|_| error(SecretStoreError::AUTH_FAILED))?;
        decode(&plain).ok_or(error(SecretStoreError::DECODE))
    }

    fn load(&self) -> Result<Items, SecretStoreError> {
        match fs::read(&self.path) {
            Ok(file) => self.decrypt(&file),
            Err(read_error) if read_error.kind() == io::ErrorKind::NotFound => Ok(Items::new()),
            Err(read_error) => Err(io_status(read_error)),
        }
    }

    fn store(&self, items: &Items) -> Result<(), SecretStoreError> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| error(SecretStoreError::INTERNAL))?;
        let sealed = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &encode(items), aad: &self.header })
            .map_err(|_| error(SecretStoreError::INTERNAL))?;
        let mut file = self.header.to_vec();
        file.extend_from_slice(&nonce);
        file.extend_from_slice(&sealed);
        write_private(&self.path, &file).map_err(io_status)
    }
}

impl SecretStore for EncryptedFileSecretStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut items = self.load()?;
        items.insert((service.to_owned(), account.to_owned()), secret.to_vec());
        self.store(&items)
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(self.load()?.remove(&(service.to_owned(), account.to_owned())))
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut items = self.load()?;
        if items.remove(&(service.to_owned(), account.to_owned())).is_some() {
            self.store(&items)?;
        }
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(self.load()?.into_keys().filter(|(candidate, _)| candidate == service).map(|(_, account)| account).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: KdfCost = KdfCost::MINIMUM;

    fn nonce(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()[HEADER_LEN..HEADER_LEN + NONCE_LEN].to_vec()
    }

    #[test]
    fn every_save_uses_a_fresh_nonce() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.bin");
        let store = EncryptedFileSecretStore::open_with_cost(&path, "pass", FAST).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..32 {
            store.save("s", "a", b"same").unwrap();
            assert!(seen.insert(nonce(&path)), "a nonce was reused");
        }
        store.delete("s", "a").unwrap();
        assert!(seen.insert(nonce(&path)), "a nonce was reused");
    }

    #[test]
    fn the_key_comes_from_argon2id_at_the_cost_in_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.bin");
        let cost = KdfCost { memory_kib: KdfCost::MINIMUM.memory_kib + 1024, iterations: 3 };
        EncryptedFileSecretStore::open_with_cost(&path, "pass", cost).unwrap().save("s", "a", b"x").unwrap();
        let file = fs::read(&path).unwrap();
        let (header, read) = parse_header(&file).unwrap();
        assert_eq!(read, cost);
        let params = Params::new(cost.memory_kib, cost.iterations, 1, Some(32)).unwrap();
        let mut key = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(b"pass", &header[HEADER_LEN - SALT_LEN..], &mut key)
            .unwrap();
        let plain = XChaCha20Poly1305::new_from_slice(&key)
            .unwrap()
            .decrypt(
                XNonce::from_slice(&file[HEADER_LEN..HEADER_LEN + NONCE_LEN]),
                Payload { msg: &file[HEADER_LEN + NONCE_LEN..], aad: &header },
            )
            .unwrap();
        assert_eq!(decode(&plain).unwrap().get(&("s".into(), "a".into())).map(Vec::as_slice), Some(&b"x"[..]));
    }

    #[test]
    fn costs_outside_the_bounds_are_refused_when_creating_and_when_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.bin");
        for cost in [
            KdfCost { memory_kib: KdfCost::MINIMUM.memory_kib - 1, iterations: 3 },
            KdfCost { memory_kib: 64 * 1024, iterations: 1 },
            KdfCost { memory_kib: KdfCost::MAXIMUM.memory_kib + 1, iterations: 3 },
            KdfCost { memory_kib: 64 * 1024, iterations: 11 },
            KdfCost { memory_kib: 8, iterations: 1 },
        ] {
            let refused = EncryptedFileSecretStore::open_with_cost(&path, "pass", cost).unwrap_err();
            assert_eq!(refused.status, SecretStoreError::PARAM, "{cost:?}");
        }
        assert!(!path.exists());

        EncryptedFileSecretStore::open_with_cost(&path, "pass", FAST).unwrap().save("s", "a", b"x").unwrap();
        let good = fs::read(&path).unwrap();
        for (offset, value) in [
            (8, u32::MAX),
            (8, 8),
            (8, KdfCost::MINIMUM.memory_kib - 1),
            (8, KdfCost::MAXIMUM.memory_kib + 1),
            (12, 0),
            (12, 1),
            (12, 11),
            (12, u32::MAX),
            (16, 0),
            (16, 2),
        ] {
            let mut crafted = good.clone();
            crafted[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            fs::write(&path, &crafted).unwrap();
            let refused = EncryptedFileSecretStore::open(&path, "pass").unwrap_err();
            assert_eq!(refused.status, SecretStoreError::DECODE, "offset {offset} value {value}");
        }
        fs::write(&path, &good).unwrap();
        assert!(EncryptedFileSecretStore::open(&path, "pass").is_ok());
        assert!(KdfCost::default().is_allowed() && KdfCost::MINIMUM.is_allowed() && KdfCost::MAXIMUM.is_allowed());
    }

    #[test]
    fn round_trips_overwrites_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("secrets.bin");
        let store = EncryptedFileSecretStore::open_with_cost(&path, "correct horse", FAST).unwrap();
        assert_eq!(store.read("s", "a").unwrap(), None);
        store.delete("s", "a").unwrap();
        assert!(!path.exists());
        store.save("s", "a", b"one").unwrap();
        store.save("s", "a", b"two").unwrap();
        store.save("s", "b", b"").unwrap();
        store.save("other", "c", b"x").unwrap();
        assert_eq!(store.read("s", "a").unwrap().as_deref(), Some(&b"two"[..]));
        assert_eq!(store.read("s", "b").unwrap().as_deref(), Some(&b""[..]));
        let mut accounts = store.accounts("s").unwrap();
        accounts.sort();
        assert_eq!(accounts, vec!["a", "b"]);
        store.delete("s", "a").unwrap();
        store.delete("s", "a").unwrap();
        assert_eq!(store.read("s", "a").unwrap(), None);

        let reopened = EncryptedFileSecretStore::open(&path, "correct horse").unwrap();
        assert_eq!(reopened.read("other", "c").unwrap().as_deref(), Some(&b"x"[..]));
    }

    #[test]
    fn file_holds_no_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.bin");
        let store = EncryptedFileSecretStore::open_with_cost(&path, "pass", FAST).unwrap();
        store.save("dev.perry.keys", "openai", b"sk-live-plaintext-marker").unwrap();
        let file = fs::read(&path).unwrap();
        for needle in [&b"sk-live-plaintext-marker"[..], b"dev.perry.keys", b"openai"] {
            assert!(!file.windows(needle.len()).any(|window| window == needle));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn wrong_passphrase_and_tampering_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.bin");
        EncryptedFileSecretStore::open_with_cost(&path, "right", FAST).unwrap().save("s", "a", b"x").unwrap();
        let wrong = EncryptedFileSecretStore::open_with_cost(&path, "wrong", FAST).unwrap_err();
        assert_eq!(wrong.status, SecretStoreError::AUTH_FAILED);

        let mut file = fs::read(&path).unwrap();
        let last = file.len() - 1;
        file[last] ^= 1;
        fs::write(&path, &file).unwrap();
        let tampered = EncryptedFileSecretStore::open_with_cost(&path, "right", FAST).unwrap_err();
        assert_eq!(tampered.status, SecretStoreError::AUTH_FAILED);

        fs::write(&path, b"not a secrets file at all, just text").unwrap();
        let foreign = EncryptedFileSecretStore::open_with_cost(&path, "right", FAST).unwrap_err();
        assert_eq!(foreign.status, SecretStoreError::DECODE);
    }

    #[test]
    fn items_encoding_round_trips_and_rejects_truncation() {
        let mut items = Items::new();
        items.insert(("s".into(), "a".into()), vec![0, 255, 7]);
        items.insert(("".into(), "".into()), Vec::new());
        let bytes = encode(&items);
        assert_eq!(decode(&bytes), Some(items));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.as_slice(), &[0]].concat()), None);
    }
}
