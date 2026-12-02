use std::{collections::BTreeMap, sync::Mutex};

use serde::Serialize;
use zeroize::Zeroizing;

use crate::{
    CryptoError,
    admin::{
        AdminRoot, AdminUnlockAuthorization, AdminVaultEnvelope, VaultCacheEnrollment,
        VaultDerivedKey,
    },
    cbor,
};

const ACCOUNT_DOMAIN: &[u8] = b"agentloom/unlock-cache-account/v1";
const BINDING_DOMAIN: &[u8] = b"agentloom/unlock-cache-binding/v1";
const CACHE_BLOB_SIZE: usize = 64;
type CacheBlob = Zeroizing<[u8; CACHE_BLOB_SIZE]>;

pub trait VaultUnlockCache {
    fn remember(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        enrollment: VaultCacheEnrollment<'_>,
    ) -> Result<(), CryptoError>;

    fn unlock(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        envelope: &AdminVaultEnvelope,
    ) -> Result<AdminRoot, CryptoError>;

    fn forget(&self, authorization: &AdminUnlockAuthorization<'_>) -> Result<(), CryptoError>;
}

#[derive(Default)]
pub struct OsKeychainStore;

#[derive(Default)]
pub struct MemoryUnlockStore {
    entries: Mutex<BTreeMap<String, CacheBlob>>,
}

#[derive(Serialize)]
struct CacheAccount<'a> {
    trust_domain_id: &'a str,
    device_id: &'a str,
}

#[derive(Serialize)]
struct CacheBinding<'a> {
    account: CacheAccount<'a>,
    vault_revision: u64,
    vault_digest: [u8; 32],
}

impl<'a> CacheBinding<'a> {
    fn from_authorization(authorization: &AdminUnlockAuthorization<'a>) -> Self {
        Self {
            account: CacheAccount {
                trust_domain_id: authorization.trust_domain_id,
                device_id: authorization.device_id.as_str(),
            },
            vault_revision: authorization.vault_revision,
            vault_digest: authorization.vault_digest,
        }
    }

    fn credential_account(&self) -> Result<String, CryptoError> {
        Ok(hex::encode(cbor::digest(ACCOUNT_DOMAIN, &self.account)?))
    }

    fn digest(&self) -> Result<[u8; 32], CryptoError> {
        cbor::digest(BINDING_DOMAIN, self)
    }
}

trait CacheBackend {
    fn store(&self, account: &str, blob: &CacheBlob) -> Result<(), CryptoError>;
    fn load(&self, account: &str) -> Result<CacheBlob, CryptoError>;
    fn remove(&self, account: &str) -> Result<(), CryptoError>;
}

impl<Backend: CacheBackend> VaultUnlockCache for Backend {
    fn remember(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        enrollment: VaultCacheEnrollment<'_>,
    ) -> Result<(), CryptoError> {
        authorization
            .check_fresh()
            .map_err(|_| CryptoError::Locked)?;
        if enrollment.trust_domain_id != authorization.trust_domain_id
            || enrollment.device_id != authorization.device_id
            || enrollment.vault_revision != authorization.vault_revision
            || enrollment.vault_digest != authorization.vault_digest
            || enrollment.policy_head != authorization.head()
        {
            return Err(CryptoError::Locked);
        }
        let binding = CacheBinding::from_authorization(authorization);
        let mut blob = Zeroizing::new([0; CACHE_BLOB_SIZE]);
        blob[..32].copy_from_slice(&binding.digest()?);
        blob[32..].copy_from_slice(&*enrollment.key);
        self.store(&binding.credential_account()?, &blob)?;
        authorization.check_fresh().map_err(|_| CryptoError::Locked)
    }

    fn unlock(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        envelope: &AdminVaultEnvelope,
    ) -> Result<AdminRoot, CryptoError> {
        envelope
            .check_authorization(authorization)
            .map_err(|_| CryptoError::Locked)?;
        let binding = CacheBinding::from_authorization(authorization);
        let blob = self.load(&binding.credential_account()?)?;
        if blob[..32] != binding.digest()? {
            return Err(CryptoError::Locked);
        }
        envelope.unlock_cached(
            authorization,
            &VaultDerivedKey::copy_from_slice(&blob[32..])?,
        )
    }

    fn forget(&self, authorization: &AdminUnlockAuthorization<'_>) -> Result<(), CryptoError> {
        authorization
            .check_fresh()
            .map_err(|_| CryptoError::Locked)?;
        let binding = CacheBinding::from_authorization(authorization);
        self.remove(&binding.credential_account()?)
    }
}

impl CacheBackend for MemoryUnlockStore {
    fn store(&self, account: &str, blob: &CacheBlob) -> Result<(), CryptoError> {
        let mut entries = self.entries.lock().map_err(|_| CryptoError::Locked)?;
        let mut copy = Zeroizing::new([0; CACHE_BLOB_SIZE]);
        copy.copy_from_slice(blob.as_ref());
        entries.insert(account.to_owned(), copy);
        Ok(())
    }

    fn load(&self, account: &str) -> Result<CacheBlob, CryptoError> {
        let entries = self.entries.lock().map_err(|_| CryptoError::Locked)?;
        let value = entries.get(account).ok_or(CryptoError::Locked)?;
        copy_blob(value.as_ref())
    }

    fn remove(&self, account: &str) -> Result<(), CryptoError> {
        self.entries
            .lock()
            .map_err(|_| CryptoError::Locked)?
            .remove(account);
        Ok(())
    }
}

impl CacheBackend for OsKeychainStore {
    fn store(&self, account: &str, blob: &CacheBlob) -> Result<(), CryptoError> {
        native::store(account, blob)
    }

    fn load(&self, account: &str) -> Result<CacheBlob, CryptoError> {
        native::load(account)
    }

    fn remove(&self, account: &str) -> Result<(), CryptoError> {
        native::remove(account)
    }
}

fn copy_blob(bytes: &[u8]) -> Result<CacheBlob, CryptoError> {
    if bytes.len() != CACHE_BLOB_SIZE {
        return Err(CryptoError::Locked);
    }
    let mut blob = Zeroizing::new([0; CACHE_BLOB_SIZE]);
    blob.copy_from_slice(bytes);
    Ok(blob)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const SERVICE: &str = "org.agentloom.admin-vault-unlock.v1";

#[cfg(target_os = "macos")]
mod native {
    use security_framework::{
        access_control::{ProtectionMode, SecAccessControl},
        passwords::{
            PasswordOptions, delete_generic_password_options, generic_password,
            set_generic_password_options,
        },
    };
    use zeroize::Zeroizing;

    use super::{CacheBlob, CryptoError, SERVICE, copy_blob};

    const ITEM_NOT_FOUND: i32 = -25300;

    fn options(account: &str) -> PasswordOptions {
        let mut options = PasswordOptions::new_generic_password(SERVICE, account);
        options.use_protected_keychain();
        options.set_access_synchronized(Some(false));
        options
    }

    pub(super) fn store(account: &str, blob: &CacheBlob) -> Result<(), CryptoError> {
        let mut creation_options = options(account);
        let access = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
            0,
        )
        .map_err(|_| CryptoError::Locked)?;
        creation_options.set_access_control(access);
        remove(account)?;
        set_generic_password_options(blob.as_ref(), creation_options)
            .map_err(|_| CryptoError::Locked)
    }

    pub(super) fn load(account: &str) -> Result<CacheBlob, CryptoError> {
        let raw =
            Zeroizing::new(generic_password(options(account)).map_err(|_| CryptoError::Locked)?);
        copy_blob(&raw)
    }

    pub(super) fn remove(account: &str) -> Result<(), CryptoError> {
        match delete_generic_password_options(options(account)) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
            Err(_) => Err(CryptoError::Locked),
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    use std::{collections::HashMap, env, path::Path};

    use secret_service::{
        EncryptionType,
        blocking::{Collection, Item, SecretService},
    };
    use zeroize::Zeroizing;

    use super::{CacheBlob, CryptoError, SERVICE, copy_blob};

    const SESSION_COLLECTION: &str = "/org/freedesktop/secrets/collection/session";
    const SECRET_TYPE: &str = "application/octet-stream";

    fn connect<'a>() -> Result<SecretService<'a>, CryptoError> {
        let local_bus = match env::var("DBUS_SESSION_BUS_ADDRESS") {
            Ok(address) => {
                (address.starts_with("unix:path=") || address.starts_with("unix:abstract="))
                    && !address.contains(';')
            }
            Err(env::VarError::NotPresent) => {
                env::var_os("XDG_RUNTIME_DIR").is_some_and(|directory| {
                    Path::new(&directory).join("bus").is_absolute()
                        && Path::new(&directory).join("bus").exists()
                })
            }
            Err(env::VarError::NotUnicode(_)) => false,
        };
        if !local_bus {
            return Err(CryptoError::Locked);
        }
        SecretService::connect(EncryptionType::Dh).map_err(|_| CryptoError::Locked)
    }

    fn collection<'a>(service: &'a SecretService<'a>) -> Result<Collection<'a>, CryptoError> {
        let collection = service
            .get_collection_by_alias("session")
            .map_err(|_| CryptoError::Locked)?;
        if collection.collection_path.as_str() != SESSION_COLLECTION
            || collection.is_locked().map_err(|_| CryptoError::Locked)?
        {
            return Err(CryptoError::Locked);
        }
        Ok(collection)
    }

    fn attributes(account: &str) -> HashMap<&str, &str> {
        HashMap::from([("application", SERVICE), ("account", account)])
    }

    fn acceptable_item(item: &Item<'_>) -> Result<(), CryptoError> {
        if !item
            .item_path
            .as_str()
            .strip_prefix(SESSION_COLLECTION)
            .is_some_and(|suffix| suffix.starts_with('/'))
            || item.is_locked().map_err(|_| CryptoError::Locked)?
        {
            return Err(CryptoError::Locked);
        }
        Ok(())
    }

    fn find_item<'a>(
        collection: &'a Collection<'a>,
        account: &str,
    ) -> Result<Option<Item<'a>>, CryptoError> {
        let mut items = collection
            .search_items(attributes(account))
            .map_err(|_| CryptoError::Locked)?;
        if items.len() > 1 {
            return Err(CryptoError::Locked);
        }
        if let Some(item) = items.pop() {
            acceptable_item(&item)?;
            Ok(Some(item))
        } else {
            Ok(None)
        }
    }

    pub(super) fn store(account: &str, blob: &CacheBlob) -> Result<(), CryptoError> {
        let service = connect()?;
        let collection = collection(&service)?;
        match find_item(&collection, account)? {
            Some(item) => item
                .set_secret(blob.as_ref(), SECRET_TYPE)
                .map_err(|_| CryptoError::Locked),
            None => {
                let item = collection
                    .create_item(
                        SERVICE,
                        attributes(account),
                        blob.as_ref(),
                        false,
                        SECRET_TYPE,
                    )
                    .map_err(|_| CryptoError::Locked)?;
                acceptable_item(&item)
            }
        }
    }

    pub(super) fn load(account: &str) -> Result<CacheBlob, CryptoError> {
        let service = connect()?;
        let collection = collection(&service)?;
        let item = find_item(&collection, account)?.ok_or(CryptoError::Locked)?;
        let raw = Zeroizing::new(item.get_secret().map_err(|_| CryptoError::Locked)?);
        copy_blob(&raw)
    }

    pub(super) fn remove(account: &str) -> Result<(), CryptoError> {
        let service = connect()?;
        let collection = collection(&service)?;
        if let Some(item) = find_item(&collection, account)? {
            item.delete().map_err(|_| CryptoError::Locked)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod native {
    use std::{
        ptr::{self, NonNull},
        slice,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };
    use zeroize::Zeroize;

    use super::{CACHE_BLOB_SIZE, CacheBlob, CryptoError, SERVICE, copy_blob};

    struct NativeCredential(NonNull<CREDENTIALW>);

    impl Drop for NativeCredential {
        fn drop(&mut self) {
            unsafe {
                let credential = self.0.as_ref();
                if credential.CredentialBlobSize as usize == CACHE_BLOB_SIZE
                    && !credential.CredentialBlob.is_null()
                {
                    slice::from_raw_parts_mut(credential.CredentialBlob, CACHE_BLOB_SIZE).zeroize();
                }
                CredFree(self.0.as_ptr().cast());
            }
        }
    }

    fn target(account: &str) -> Vec<u16> {
        format!("{SERVICE}:{account}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    fn read(target: &[u16]) -> Result<Option<NativeCredential>, CryptoError> {
        let mut pointer = ptr::null_mut();
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pointer) } == 0 {
            return if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(CryptoError::Locked)
            };
        }
        let data = NativeCredential(NonNull::new(pointer).ok_or(CryptoError::Locked)?);
        if unsafe { data.0.as_ref() }.Persist != CRED_PERSIST_LOCAL_MACHINE {
            return Err(CryptoError::Locked);
        }
        Ok(Some(data))
    }

    pub(super) fn store(account: &str, blob: &CacheBlob) -> Result<(), CryptoError> {
        let mut target = target(account);
        read(&target)?;
        let mut data = copy_blob(blob.as_ref())?;
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: CACHE_BLOB_SIZE as u32,
            CredentialBlob: data.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(CryptoError::Locked);
        }
        Ok(())
    }

    pub(super) fn load(account: &str) -> Result<CacheBlob, CryptoError> {
        let credential = read(&target(account))?.ok_or(CryptoError::Locked)?;
        let data = unsafe { credential.0.as_ref() };
        if data.CredentialBlobSize as usize != CACHE_BLOB_SIZE || data.CredentialBlob.is_null() {
            return Err(CryptoError::Locked);
        }
        copy_blob(unsafe { slice::from_raw_parts(data.CredentialBlob, CACHE_BLOB_SIZE) })
    }

    pub(super) fn remove(account: &str) -> Result<(), CryptoError> {
        let target = target(account);
        if read(&target)?.is_none() {
            return Ok(());
        }
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0
            && unsafe { GetLastError() } != ERROR_NOT_FOUND
        {
            return Err(CryptoError::Locked);
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod native {
    use super::{CacheBlob, CryptoError};

    pub(super) fn store(_: &str, _: &CacheBlob) -> Result<(), CryptoError> {
        Err(CryptoError::Locked)
    }

    pub(super) fn load(_: &str) -> Result<CacheBlob, CryptoError> {
        Err(CryptoError::Locked)
    }

    pub(super) fn remove(_: &str) -> Result<(), CryptoError> {
        Err(CryptoError::Locked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceId;

    const DOMAIN: &str = "synthetic-cache-domain";
    const PASSWORD: &str = "synthetic cache password";

    fn authorization<'a>(
        domain: &'a str,
        device: &'a DeviceId,
        root: &AdminRoot,
        revision: u64,
        digest: [u8; 32],
    ) -> AdminUnlockAuthorization<'a> {
        AdminUnlockAuthorization::new(
            domain,
            1,
            revision,
            digest,
            root.signing_public_key(),
            root.recipient_public_key(),
            device,
        )
    }

    #[test]
    fn cache_requires_a_password_enrollment_and_exact_policy_binding() {
        let root = AdminRoot::from_entropy(&[11; 32]).unwrap();
        let device: DeviceId = format!("dev-{}", "ad".repeat(32)).parse().unwrap();
        let other_device: DeviceId = format!("dev-{}", "ab".repeat(32)).parse().unwrap();
        let envelope = AdminVaultEnvelope::seal(&root, PASSWORD, DOMAIN, 1, 1).unwrap();
        let current = authorization(DOMAIN, &device, &root, 1, envelope.digest().unwrap());
        let cache = MemoryUnlockStore::default();
        let locked = Some(CryptoError::Locked);
        assert_eq!(cache.unlock(&current, &envelope).err(), locked);
        let other = authorization(DOMAIN, &other_device, &root, 1, envelope.digest().unwrap());
        let (_, wrong_enrollment) = envelope.unlock_for_remembering(&other, PASSWORD).unwrap();
        assert_eq!(cache.remember(&current, wrong_enrollment).err(), locked);
        let (_, enrollment) = envelope.unlock_for_remembering(&current, PASSWORD).unwrap();
        cache.remember(&current, enrollment).unwrap();
        assert_eq!(
            cache
                .unlock(&current, &envelope)
                .unwrap()
                .root_fingerprint(),
            root.root_fingerprint()
        );
        assert_eq!(cache.unlock(&other, &envelope).err(), locked);
        assert_eq!(
            cache
                .unlock(
                    &authorization(
                        "other-synthetic-domain",
                        &device,
                        &root,
                        1,
                        envelope.digest().unwrap()
                    ),
                    &envelope
                )
                .err(),
            locked
        );
        assert_eq!(
            cache
                .unlock(
                    &authorization(DOMAIN, &device, &root, 1, [12; 32]),
                    &envelope
                )
                .err(),
            locked
        );
        let rotated = AdminVaultEnvelope::seal(&root, PASSWORD, DOMAIN, 1, 2).unwrap();
        let next = authorization(DOMAIN, &device, &root, 2, rotated.digest().unwrap());
        assert_eq!(cache.unlock(&next, &envelope).err(), locked);
        assert_eq!(cache.unlock(&next, &rotated).err(), locked);
        let same_revision_new_ciphertext =
            AdminVaultEnvelope::seal(&root, PASSWORD, DOMAIN, 1, 1).unwrap();
        let exact_digest_changed = authorization(
            DOMAIN,
            &device,
            &root,
            1,
            same_revision_new_ciphertext.digest().unwrap(),
        );
        assert_eq!(
            cache
                .unlock(&exact_digest_changed, &same_revision_new_ciphertext)
                .err(),
            locked
        );
        let binding = CacheBinding::from_authorization(&current);
        let account = binding.credential_account().unwrap();
        cache.entries.lock().unwrap().get_mut(&account).unwrap()[32] ^= 1;
        assert_eq!(cache.unlock(&current, &envelope).err(), locked);
        cache.forget(&current).unwrap();
        assert_eq!(cache.unlock(&current, &envelope).err(), locked);
    }
}
