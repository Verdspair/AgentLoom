use crate::{
    control::{ControlMessage, MAX_FRAME_BYTES},
    error::{NetError, Result},
};
use loom_crypto::{cbor, device::DeviceId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct OperationKey(DeviceId, Uuid);

#[derive(Serialize, Deserialize)]
enum Record {
    Begin(OperationKey, [u8; 32]),
    Complete(OperationKey, [u8; 32], ControlMessage),
}

struct Entry {
    fingerprint: [u8; 32],
    reply: Option<ControlMessage>,
}

struct JournalState {
    file: Option<File>,
    entries: BTreeMap<OperationKey, Entry>,
    healthy: bool,
}

pub struct OperationJournal {
    state: Mutex<JournalState>,
    capacity: usize,
}

pub(crate) enum Reservation {
    New,
    Pending,
    Complete(ControlMessage),
    Conflict,
}

impl OperationJournal {
    pub fn open(path: &Path, capacity: usize) -> Result<Self> {
        if capacity == 0 {
            return Err(NetError::Invalid("operation journal capacity"));
        }
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| !metadata.is_file())
        {
            return Err(NetError::Invalid("operation journal file"));
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(NetError::Invalid("operation journal file"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if file.metadata()?.mode() & 0o077 != 0 {
                return Err(NetError::Invalid("operation journal permissions"));
            }
        }
        file.try_lock().map_err(|_| NetError::Unavailable)?;
        let entries = Self::read_records(&file, capacity)?;
        #[cfg(unix)]
        if let Some(parent) = path.parent() {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            File::open(parent)?.sync_all()?;
        }
        Ok(Self {
            state: Mutex::new(JournalState {
                file: Some(file),
                entries,
                healthy: true,
            }),
            capacity,
        })
    }

    pub fn in_memory(capacity: usize) -> Result<Self> {
        if capacity == 0 {
            return Err(NetError::Invalid("operation journal capacity"));
        }
        Ok(Self {
            state: Mutex::new(JournalState {
                file: None,
                entries: BTreeMap::new(),
                healthy: true,
            }),
            capacity,
        })
    }

    pub fn recover_pending(
        &mut self,
        peer: DeviceId,
        request: &ControlMessage,
        definitive_reply: ControlMessage,
    ) -> Result<()> {
        let (operation_id, fingerprint) = request.operation_fingerprint()?;
        self.complete(peer, operation_id, fingerprint, definitive_reply)
    }

    fn read_records(mut file: &File, capacity: usize) -> Result<BTreeMap<OperationKey, Entry>> {
        let length = file.metadata()?.len();
        let mut entries = BTreeMap::new();
        let mut valid_bytes = 0;
        while valid_bytes < length {
            let mut prefix = [0; 4];
            if length - valid_bytes < 4 {
                break;
            }
            file.read_exact(&mut prefix)?;
            let frame_len = u32::from_be_bytes(prefix);
            if frame_len == 0 || frame_len as usize > MAX_FRAME_BYTES * 2 {
                return Err(NetError::Protocol);
            }
            if length - valid_bytes - 4 < u64::from(frame_len) {
                break;
            }
            let mut frame = vec![0; frame_len as usize];
            file.read_exact(&mut frame)?;
            match cbor::from_slice_exact(&frame)? {
                Record::Begin(key, fingerprint) => {
                    if entries.len() >= capacity
                        || entries
                            .insert(
                                key,
                                Entry {
                                    fingerprint,
                                    reply: None,
                                },
                            )
                            .is_some()
                    {
                        return Err(NetError::Conflict);
                    }
                }
                Record::Complete(key, fingerprint, reply) => {
                    let entry = entries.get_mut(&key).ok_or(NetError::Protocol)?;
                    if entry.fingerprint != fingerprint
                        || entry.reply.is_some()
                        || !reply.is_final_ack(key.1)
                    {
                        return Err(NetError::Protocol);
                    }
                    entry.reply = Some(reply);
                }
            }
            valid_bytes += 4 + u64::from(frame_len);
        }
        if valid_bytes != length {
            file.set_len(valid_bytes)?;
            file.sync_all()?;
        }
        file.seek(SeekFrom::Start(valid_bytes))?;
        Ok(entries)
    }

    fn append(state: &mut JournalState, record: &Record) -> Result<()> {
        let Some(file) = state.file.as_mut() else {
            return Ok(());
        };
        let bytes = cbor::to_vec(record)?;
        if bytes.is_empty() || bytes.len() > MAX_FRAME_BYTES * 2 {
            return Err(NetError::Protocol);
        }
        let persisted = file
            .write_all(&(bytes.len() as u32).to_be_bytes())
            .and_then(|()| file.write_all(&bytes))
            .and_then(|()| file.sync_all());
        if persisted.is_err() {
            state.healthy = false;
        }
        Ok(persisted?)
    }

    pub(crate) fn reserve(
        &self,
        peer: DeviceId,
        operation_id: Uuid,
        fingerprint: [u8; 32],
    ) -> Result<Reservation> {
        let mut state = self.state.lock().map_err(|_| NetError::Unavailable)?;
        if !state.healthy {
            return Err(NetError::Unavailable);
        }
        let key = OperationKey(peer, operation_id);
        if let Some(entry) = state.entries.get(&key) {
            return Ok(if entry.fingerprint != fingerprint {
                Reservation::Conflict
            } else if let Some(reply) = &entry.reply {
                Reservation::Complete(reply.clone())
            } else {
                Reservation::Pending
            });
        }
        if state.entries.len() >= self.capacity {
            return Err(NetError::RateLimited);
        }
        Self::append(&mut state, &Record::Begin(key.clone(), fingerprint))?;
        state.entries.insert(
            key,
            Entry {
                fingerprint,
                reply: None,
            },
        );
        Ok(Reservation::New)
    }

    pub(crate) fn complete(
        &self,
        peer: DeviceId,
        operation_id: Uuid,
        fingerprint: [u8; 32],
        reply: ControlMessage,
    ) -> Result<()> {
        let mut state = self.state.lock().map_err(|_| NetError::Unavailable)?;
        if !state.healthy {
            return Err(NetError::Unavailable);
        }
        let key = OperationKey(peer, operation_id);
        let entry = state.entries.get(&key).ok_or(NetError::Conflict)?;
        if entry.fingerprint != fingerprint
            || entry.reply.is_some()
            || !reply.is_final_ack(operation_id)
        {
            return Err(NetError::Conflict);
        }
        Self::append(
            &mut state,
            &Record::Complete(key.clone(), fingerprint, reply.clone()),
        )?;
        state.entries.get_mut(&key).ok_or(NetError::Conflict)?.reply = Some(reply);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::OperationStatus;
    use loom_crypto::device::DeviceIdentity;

    #[test]
    fn recovered_partial_tail_does_not_replay_pending_mutation() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("transactions");
        let id = Uuid::new_v4();
        let peer = DeviceIdentity::from_secret_seeds(&[4; 32], &[9; 32])
            .unwrap()
            .id()
            .clone();
        let request = ControlMessage::RequestObjects {
            operation_id: id,
            workspace: "demo".to_owned(),
            manifests: vec![[7; 32]],
        };
        let (_, fingerprint) = request.operation_fingerprint().unwrap();
        let journal = OperationJournal::open(&path, 1).unwrap();
        assert!(OperationJournal::open(&path, 1).is_err());
        assert!(matches!(
            journal.reserve(peer.clone(), id, fingerprint).unwrap(),
            Reservation::New
        ));
        drop(journal);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&[0, 0, 0, 15, 3, 0]).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut journal = OperationJournal::open(&path, 1).unwrap();
        assert!(matches!(
            journal.reserve(peer.clone(), id, fingerprint).unwrap(),
            Reservation::Pending
        ));
        assert!(matches!(
            journal.reserve(peer.clone(), id, [0; 32]).unwrap(),
            Reservation::Conflict
        ));
        assert!(matches!(
            journal.reserve(peer.clone(), Uuid::new_v4(), fingerprint),
            Err(NetError::RateLimited)
        ));
        let ack = ControlMessage::Ack {
            operation_id: id,
            status: OperationStatus::Applied,
            receipt: vec![7],
        };
        journal
            .recover_pending(peer.clone(), &request, ack.clone())
            .unwrap();
        assert!(
            matches!(journal.reserve(peer, id, fingerprint).unwrap(), Reservation::Complete(reply) if reply == ack)
        );
    }
}
