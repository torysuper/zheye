//! Endpoint-bound local credentials. History exports never need either of these files.
use std::{
    fs::{self, DirBuilder},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, ensure};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const FORMAT: &[u8] = b"ZYK1";
pub const MAX_SECRET: usize = 16 * 1024;

pub struct Credentials(PathBuf);

fn random(bytes: &mut [u8]) -> Result<()> {
    SystemRandom::new()
        .fill(bytes)
        .map_err(|_| anyhow!("无法生成随机数"))
}

fn staged(dir: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

impl Credentials {
    pub fn new(root: &Path) -> Self {
        Self(root.join("credentials"))
    }

    fn path(&self, endpoint: &str) -> PathBuf {
        let id = blake3::hash(endpoint.as_bytes()).to_hex();
        self.0.join(format!("{id}.enc"))
    }

    pub fn contains(&self, endpoint: &str) -> bool {
        self.path(endpoint).is_file()
    }

    fn key(&self, create: bool) -> Result<LessSafeKey> {
        let path = self.0.join("local.key");
        if create && !path.try_exists()? {
            let mut dir = DirBuilder::new();
            dir.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dir.mode(0o700);
            }
            dir.create(&self.0)?;
            let mut key = Zeroizing::new([0; 32]);
            random(key.as_mut())?;
            if let Err(e) = staged(&self.0, key.as_ref())?.persist_noclobber(&path)
                && e.error.kind() != ErrorKind::AlreadyExists
            {
                return Err(e.error.into());
            }
        }
        let material = Zeroizing::new(fs::read(path).context("无法读取本机加密密钥")?);
        Ok(LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &material).map_err(|_| anyhow!("本机加密密钥无效"))?,
        ))
    }

    pub fn put(&self, endpoint: &str, secret: &str) -> Result<()> {
        ensure!(
            !endpoint.is_empty()
                && (1..=MAX_SECRET).contains(&secret.len())
                && !secret.chars().any(char::is_control),
            "API 密钥格式无效"
        );
        let key = self.key(true)?;
        let mut nonce = [0; NONCE_LEN];
        random(&mut nonce)?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(secret.len() + AES_256_GCM.tag_len()));
        bytes.extend_from_slice(secret.as_bytes());
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(endpoint.as_bytes()),
            &mut *bytes,
        )
        .map_err(|_| anyhow!("加密失败"))?;
        let record = [FORMAT, &nonce, &bytes].concat();
        staged(&self.0, &record)?.persist(self.path(endpoint))?;
        Ok(())
    }

    pub fn get(&self, endpoint: &str) -> Result<Zeroizing<String>> {
        let mut record = match fs::read(self.path(endpoint)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Zeroizing::default()),
            other => Zeroizing::new(other?),
        };
        ensure!(
            record.starts_with(FORMAT) && record.len() > FORMAT.len() + NONCE_LEN,
            "密钥文件无效"
        );
        let (nonce, ciphertext) = record[FORMAT.len()..].split_at_mut(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow!("密钥文件无效"))?;
        let secret = self
            .key(false)?
            .open_in_place(nonce, Aad::from(endpoint.as_bytes()), ciphertext)
            .map_err(|_| anyhow!("密钥验证失败"))?;
        Ok(Zeroizing::new(std::str::from_utf8(secret)?.to_owned()))
    }

    pub fn remove(&self, endpoint: &str) -> Result<()> {
        match fs::remove_file(self.path(endpoint)) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_encrypted_isolated_and_survive_restarts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let vault = Credentials::new(root.path());
        let a = "https://a.example/v1";
        let b = "https://b.example/v1";
        let value = "synthetic-access-key";
        assert!(vault.get(a)?.is_empty() && !vault.0.exists());
        vault.put(a, value)?;
        let saved = fs::read(vault.path(a))?;
        assert!(!saved.windows(value.len()).any(|s| s == value.as_bytes()));
        vault.put(a, value)?;
        assert_ne!(saved, fs::read(vault.path(a))?);
        let vault = Credentials::new(root.path());
        assert_eq!(*vault.get(a)?, value);
        assert!(vault.get(b)?.is_empty());
        fs::copy(vault.path(a), vault.path(b))?;
        assert!(vault.get(b).is_err());
        vault.put(b, "other")?;
        let mut damaged = saved;
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(vault.path(a), damaged)?;
        assert!(vault.get(a).is_err());
        vault.remove(a)?;
        assert!(!vault.contains(a) && vault.get(a)?.is_empty());
        assert_eq!(*vault.get(b)?, "other");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [vault.0.clone(), vault.path(b), vault.0.join("local.key")] {
                assert_eq!(fs::metadata(path)?.permissions().mode() & 0o077, 0);
            }
        }
        Ok(())
    }
}
