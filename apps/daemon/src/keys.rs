// SPDX-License-Identifier: MPL-2.0

use std::{collections::HashMap, sync::Arc, time::Duration};

use async_trait::async_trait;
use secret_service::{EncryptionType, SecretService};
use sha2::{Digest, Sha256};
use tokio::{runtime::Handle, time::timeout};
use tuxt_storage::{Error, Key, KeySource, Mode, Result};
use zeroize::Zeroizing;

pub fn tag(key: &Key) -> [u8; 32] {
    Sha256::digest(key.0.as_ref()).into()
}

#[async_trait]
pub trait Vault: Sync + Send {
    async fn fetch(&self, mode: Mode, interactive: bool) -> Result<Key>;
}

pub struct Source {
    pub vault: Arc<dyn Vault>,
    pub runtime: Handle,
    pub interactive: bool,
    pub tag: tokio::sync::oneshot::Sender<[u8; 32]>,
}

impl KeySource for Source {
    fn load(self, mode: Mode) -> Result<Key> {
        // Invoked on the dedicated storage thread after path validation.
        let key = self.runtime.block_on(async {
            timeout(
                Duration::from_secs(if self.interactive { 90 } else { 10 }),
                self.vault.fetch(mode, self.interactive),
            )
            .await
            .map_err(|_| Error::Unavailable)?
        })?;
        self.tag.send(tag(&key)).map_err(|_| Error::Stopped)?;
        Ok(key)
    }
}

pub struct Desktop;

fn map(error: secret_service::Error) -> Error {
    match error {
        secret_service::Error::Locked | secret_service::Error::Prompt => Error::Locked,
        _ => Error::Unavailable,
    }
}

fn attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", "tuxt-messenger"), ("purpose", "history-v1")])
}

#[async_trait]
impl Vault for Desktop {
    async fn fetch(&self, mode: Mode, interactive: bool) -> Result<Key> {
        let service = SecretService::connect(EncryptionType::Dh)
            .await
            .map_err(map)?;
        let matches = service.search_items(attributes()).await.map_err(map)?;
        let mut items = matches.unlocked;
        items.extend(matches.locked);
        match (mode, items.as_slice()) {
            (Mode::Create, []) => {
                let collection = service.get_default_collection().await.map_err(map)?;
                if interactive && collection.is_locked().await.map_err(map)? {
                    collection.unlock().await.map_err(map)?;
                }
                collection.ensure_unlocked().await.map_err(map)?;

                let mut key = Zeroizing::new([0u8; 32]);
                getrandom::fill(key.as_mut()).map_err(|_| Error::Unavailable)?;
                let item = collection
                    .create_item(
                        "Tuxt Messenger history",
                        attributes(),
                        key.as_ref(),
                        false,
                        "application/octet-stream",
                    )
                    .await
                    .map_err(map)?;
                let saved = Zeroizing::new(item.get_secret().await.map_err(map)?);
                if saved.as_slice() != key.as_ref() {
                    return Err(Error::Unavailable);
                }
                Ok(Key(key))
            }
            (Mode::Existing, [item]) => {
                if interactive && item.is_locked().await.map_err(map)? {
                    item.unlock().await.map_err(map)?;
                }
                item.ensure_unlocked().await.map_err(map)?;
                let data = Zeroizing::new(item.get_secret().await.map_err(map)?);
                let mut key = Zeroizing::new([0u8; 32]);
                if data.len() != key.len() {
                    return Err(Error::MissingKey);
                }
                key.copy_from_slice(&data);
                Ok(Key(key))
            }
            (Mode::Existing, []) => Err(Error::MissingKey),
            _ => Err(Error::Conflict),
        }
    }
}
