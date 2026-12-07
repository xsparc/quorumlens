//! A bounded, checksummed WAL shared by native and modeled storage.
//!
//! Every native mutation is serialized and synced before it becomes visible or
//! its OpenRaft completion is reported. The model uses the same encoding and
//! recovery path; its explicit early-ack switch is an educational fault.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::ops::RangeBounds;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use fs2::FileExt;
use openraft::storage::{LogFlushed, RaftLogStorage, RaftStateMachine};
use openraft::{
    BasicNode, EntryPayload, ErrorSubject, ErrorVerb, LogId, LogState, OptionalSend, RaftLogReader,
    RaftSnapshotBuilder, Snapshot, SnapshotMeta, StorageError, StoredMembership, ToStorageResult,
    Vote,
};
use serde::{Deserialize, Serialize};

use crate::types::{Entry, Response, TypeConfig};

pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 4096;
pub const MAX_LOG_ENTRIES: usize = 10_000;
pub const MAX_WAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 48 * 1024 * 1024;
const MAGIC: &[u8] = b"QUORUMLENS-WAL-1\n";
const FRAME_MAGIC: &[u8; 4] = b"QLR1";
const FRAME_HEADER: usize = 16;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn lock<T>(mutex: &Mutex<T>) -> io::Result<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| io::Error::other("storage lock poisoned"))
}

fn storage_error(error: io::Error) -> StorageError<u64> {
    Err::<(), _>(error)
        .sto_res(|| (ErrorSubject::Store, ErrorVerb::Write))
        .unwrap_err()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Applied {
    last_applied: Option<LogId<u64>>,
    membership: StoredMembership<u64, BasicNode>,
    data: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSnapshot {
    meta: SnapshotMeta<u64, BasicNode>,
    applied: Applied,
}

#[derive(Clone, Debug, Default)]
struct State {
    vote: Option<Vote<u64>>,
    logs: BTreeMap<u64, Entry>,
    last_purged: Option<LogId<u64>>,
    applied: Applied,
    snapshot: Option<StoredSnapshot>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", deny_unknown_fields)]
enum Record {
    Vote(Vote<u64>),
    Append(Vec<Entry>),
    Truncate(LogId<u64>),
    Purge(LogId<u64>),
    Apply(Vec<Entry>),
    Snapshot(StoredSnapshot),
    Install(StoredSnapshot),
}

fn validate_pair(key: &str, value: &str) -> io::Result<()> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES || value.len() > MAX_VALUE_BYTES {
        return Err(invalid("key or value exceeds storage contract"));
    }
    Ok(())
}

impl State {
    fn update(&mut self, record: &Record) -> io::Result<Vec<Response>> {
        let mut responses = Vec::new();
        match record {
            Record::Vote(vote) => {
                if self.vote.is_some_and(|old| *vote < old) {
                    return Err(invalid("vote cannot regress"));
                }
                self.vote = Some(*vote);
            }
            Record::Append(entries) => {
                for entry in entries {
                    if let EntryPayload::Normal(request) = &entry.payload {
                        validate_pair(&request.key, &request.value)?;
                    }
                    let index = entry.log_id.index;
                    if self.last_purged.is_some_and(|last| index <= last.index) {
                        // An obsolete append cannot resurrect a purged entry.
                        continue;
                    }
                    let previous = self
                        .logs
                        .last_key_value()
                        .map(|(index, _)| *index)
                        .or(self.last_purged.map(|id| id.index));
                    if previous.is_some_and(|last| index > last.saturating_add(1)) {
                        return Err(invalid("log append would create a hole"));
                    }
                    if let Some(existing) = self.logs.get(&index) {
                        if serde_json::to_vec(existing)? != serde_json::to_vec(entry)? {
                            return Err(invalid("conflicting log must be truncated first"));
                        }
                    } else if self.logs.len() >= MAX_LOG_ENTRIES {
                        return Err(invalid("retained log limit reached"));
                    }
                    self.logs.insert(index, entry.clone());
                }
            }
            Record::Truncate(since) => {
                if self
                    .applied
                    .last_applied
                    .is_some_and(|id| since.index <= id.index)
                {
                    return Err(invalid("cannot truncate applied logs"));
                }
                self.logs.retain(|index, _| *index < since.index);
            }
            Record::Purge(upto) => {
                if self.last_purged.is_some_and(|last| upto.index < last.index) {
                    return Err(invalid("purged log cannot regress"));
                }
                // The Raft owner establishes the applied/snapshot boundary.
                // The log-storage trait is deliberately independent of the
                // state-machine trait, including during startup recovery.
                self.logs.retain(|index, _| *index > upto.index);
                self.last_purged = Some(*upto);
            }
            Record::Apply(entries) => {
                for entry in entries {
                    if self
                        .applied
                        .last_applied
                        .is_some_and(|last| entry.log_id.index <= last.index)
                    {
                        return Err(invalid("applied log cannot regress or repeat"));
                    }
                    let value = match &entry.payload {
                        EntryPayload::Blank => None,
                        EntryPayload::Normal(request) => {
                            validate_pair(&request.key, &request.value)?;
                            if !self.applied.data.contains_key(&request.key)
                                && self.applied.data.len() >= MAX_LOG_ENTRIES
                            {
                                return Err(invalid("key count limit reached"));
                            }
                            self.applied
                                .data
                                .insert(request.key.clone(), request.value.clone())
                        }
                        EntryPayload::Membership(membership) => {
                            self.applied.membership =
                                StoredMembership::new(Some(entry.log_id), membership.clone());
                            None
                        }
                    };
                    self.applied.last_applied = Some(entry.log_id);
                    responses.push(Response { value });
                }
            }
            Record::Snapshot(snapshot) | Record::Install(snapshot) => {
                if snapshot.meta.last_log_id != snapshot.applied.last_applied
                    || snapshot.meta.last_membership != snapshot.applied.membership
                {
                    return Err(invalid("snapshot metadata does not match state"));
                }
                if snapshot.applied.data.len() > MAX_LOG_ENTRIES {
                    return Err(invalid("snapshot key count limit reached"));
                }
                for (key, value) in &snapshot.applied.data {
                    validate_pair(key, value)?;
                }
                if matches!(record, Record::Install(_)) {
                    if snapshot.applied.last_applied < self.applied.last_applied {
                        return Err(invalid("snapshot cannot revert applied state"));
                    }
                    self.applied = snapshot.applied.clone();
                }
                self.snapshot = Some(snapshot.clone());
            }
        }
        Ok(responses)
    }
}

/// The explicit disk model used by synthetic failure investigations.
///
/// `crash` discards bytes not made durable. It invalidates old store handles.
/// This models a persistence contract, not a particular physical device.
#[derive(Clone, Default)]
pub struct ModelDisk(Arc<Mutex<DiskImage>>);

#[derive(Default)]
struct DiskImage {
    volatile: Vec<u8>,
    durable: Vec<u8>,
    epoch: u64,
    early_ack: bool,
    open: bool,
}

impl ModelDisk {
    pub fn new() -> Self {
        Self::default()
    }

    /// Deliberately break persistence only in an explicitly modeled scenario.
    pub fn set_early_ack(&self, enabled: bool) -> io::Result<()> {
        lock(&self.0)?.early_ack = enabled;
        Ok(())
    }

    pub fn crash(&self) -> io::Result<()> {
        let mut disk = lock(&self.0)?;
        disk.volatile = disk.durable.clone();
        disk.epoch = disk
            .epoch
            .checked_add(1)
            .ok_or_else(|| invalid("disk epoch exhausted"))?;
        disk.early_ack = false;
        disk.open = false;
        Ok(())
    }

    pub fn byte_counts(&self) -> io::Result<(usize, usize)> {
        let disk = lock(&self.0)?;
        Ok((disk.volatile.len(), disk.durable.len()))
    }
}

enum Backend {
    Native { wal: File, _ownership: File },
    Model { disk: ModelDisk, epoch: u64 },
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Self::Model { disk, epoch } = self {
            if let Ok(mut image) = disk.0.lock() {
                if image.epoch == *epoch {
                    image.open = false;
                }
            }
        }
    }
}

impl Backend {
    fn check_epoch(&self) -> io::Result<()> {
        if let Self::Model { disk, epoch } = self {
            if lock(&disk.0)?.epoch != *epoch {
                return Err(io::Error::other("store handle predates modeled crash"));
            }
        }
        Ok(())
    }

    fn append_synced(&mut self, frame: &[u8]) -> io::Result<()> {
        match self {
            Self::Native { wal, .. } => {
                wal.write_all(frame)?;
                wal.sync_all()
            }
            Self::Model { disk, epoch } => {
                let mut image = lock(&disk.0)?;
                if image.epoch != *epoch {
                    return Err(io::Error::other("store handle predates modeled crash"));
                }
                image.volatile.extend_from_slice(frame);
                if !image.early_ack {
                    image.durable = image.volatile.clone();
                }
                Ok(())
            }
        }
    }
}

struct Inner {
    backend: Backend,
    state: State,
    bytes: u64,
    failed: bool,
}

impl Inner {
    fn commit(&mut self, record: Record) -> io::Result<Vec<Response>> {
        if self.failed {
            return Err(io::Error::other(
                "storage requires restart after an I/O failure",
            ));
        }
        self.backend.check_epoch()?;
        let mut next = self.state.clone();
        let responses = next.update(&record)?;
        let payload = serde_json::to_vec(&record)?;
        if payload.len() > MAX_RECORD_BYTES {
            return Err(invalid("WAL record limit reached"));
        }
        let mut frame = Vec::with_capacity(FRAME_HEADER + payload.len());
        frame.extend_from_slice(FRAME_MAGIC);
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&crc32fast::hash(&payload).to_le_bytes());
        frame.extend_from_slice(&crc32fast::hash(&frame).to_le_bytes());
        frame.extend_from_slice(&payload);
        if self.bytes + frame.len() as u64 > MAX_WAL_BYTES {
            return Err(invalid("WAL byte limit reached; create a new experiment"));
        }
        if let Err(error) = self.backend.append_synced(&frame) {
            self.failed = true;
            return Err(error);
        }
        self.bytes += frame.len() as u64;
        self.state = next;
        Ok(responses)
    }
}

/// Cloneable log store and state machine. Clones share one serialized WAL.
#[derive(Clone)]
pub struct Store(Arc<Mutex<Inner>>);

impl Store {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = checked_directory(path.as_ref())?;
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            if entry.file_name() != "store.lock"
                && entry.file_name() != "quorumlens.wal"
                && entry.file_name() != "node.json"
            {
                return Err(invalid("storage directory contains unrelated files"));
            }
            if !entry.file_type()?.is_file() || is_reparse(&fs::symlink_metadata(entry.path())?) {
                return Err(invalid("storage files must be regular files"));
            }
            if entry.file_name() == "node.json" && entry.metadata()?.len() > 4096 {
                return Err(invalid("node identity record exceeds limit"));
            }
        }
        let ownership = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.join("store.lock"))?;
        ownership
            .try_lock_exclusive()
            .map_err(|_| io::Error::other("storage directory is already open"))?;
        let wal_path = path.join("quorumlens.wal");
        let mut wal = match OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&wal_path)
        {
            Ok(mut wal) => {
                wal.write_all(MAGIC)?;
                wal.sync_all()?;
                sync_directory(&path)?;
                wal
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                OpenOptions::new().read(true).write(true).open(&wal_path)?
            }
            Err(error) => return Err(error),
        };
        if wal.metadata()?.len() > MAX_WAL_BYTES {
            return Err(invalid("WAL byte limit exceeded"));
        }
        wal.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        wal.read_to_end(&mut bytes)?;
        let (state, complete) = recover(&bytes)?;
        if complete < bytes.len() {
            wal.set_len(complete as u64)?;
            wal.sync_all()?;
        }
        wal.seek(SeekFrom::End(0))?;
        Ok(Self(Arc::new(Mutex::new(Inner {
            backend: Backend::Native {
                wal,
                _ownership: ownership,
            },
            state,
            bytes: complete as u64,
            failed: false,
        }))))
    }

    pub fn open_model(disk: ModelDisk) -> io::Result<Self> {
        let (state, bytes, epoch) = {
            let mut image = lock(&disk.0)?;
            if image.open {
                return Err(io::Error::other("modeled disk is already open"));
            }
            if image.volatile.is_empty() {
                image.volatile.extend_from_slice(MAGIC);
                image.durable = image.volatile.clone();
            }
            let (state, complete) = recover(&image.volatile)?;
            image.volatile.truncate(complete);
            image.open = true;
            (state, complete as u64, image.epoch)
        };
        Ok(Self(Arc::new(Mutex::new(Inner {
            backend: Backend::Model { disk, epoch },
            state,
            bytes,
            failed: false,
        }))))
    }

    pub fn get(&self, key: &str) -> io::Result<Option<String>> {
        let inner = lock(&self.0)?;
        inner.backend.check_epoch()?;
        if inner.failed {
            return Err(io::Error::other(
                "storage requires restart after an I/O failure",
            ));
        }
        Ok(inner.state.applied.data.get(key).cloned())
    }

    /// Preflight for serialized client writes; reserve capacity for Raft metadata.
    pub fn can_accept_put(&self, key: &str, value: &str) -> io::Result<()> {
        validate_pair(key, value)?;
        let inner = lock(&self.0)?;
        inner.backend.check_epoch()?;
        if inner.failed
            || inner.state.logs.len() >= MAX_LOG_ENTRIES - 512
            || inner.bytes >= MAX_WAL_BYTES - 8 * 1024 * 1024
        {
            return Err(io::Error::other("experiment storage capacity exhausted"));
        }
        Ok(())
    }

    pub fn wal_bytes(&self) -> io::Result<u64> {
        Ok(lock(&self.0)?.bytes)
    }

    // Keep the error type required by the OpenRaft storage interfaces.
    #[allow(clippy::result_large_err)]
    fn commit(&self, record: Record) -> Result<Vec<Response>, StorageError<u64>> {
        lock(&self.0)
            .and_then(|mut inner| inner.commit(record))
            .map_err(storage_error)
    }
}

fn recover(bytes: &[u8]) -> io::Result<(State, usize)> {
    if bytes.len() > MAX_WAL_BYTES as usize || !bytes.starts_with(MAGIC) {
        return Err(invalid("invalid WAL header or size"));
    }
    let mut state = State::default();
    let mut offset = MAGIC.len();
    while offset < bytes.len() {
        let remaining = &bytes[offset..];
        if remaining.len() < FRAME_HEADER {
            // Only an incomplete final frame can be discarded. A complete bad
            // header or payload is corruption and fails closed.
            return Ok((state, offset));
        }
        if &remaining[..4] != FRAME_MAGIC
            || crc32fast::hash(&remaining[..12])
                != u32::from_le_bytes(remaining[12..16].try_into().unwrap())
        {
            return Err(invalid("WAL frame header checksum mismatch"));
        }
        let length = u32::from_le_bytes(remaining[4..8].try_into().unwrap()) as usize;
        if length > MAX_RECORD_BYTES {
            return Err(invalid("WAL frame length exceeds limit"));
        }
        let end = FRAME_HEADER
            .checked_add(length)
            .ok_or_else(|| invalid("invalid WAL frame length"))?;
        if remaining.len() < end {
            return Ok((state, offset));
        }
        let payload = &remaining[FRAME_HEADER..end];
        if crc32fast::hash(payload) != u32::from_le_bytes(remaining[8..12].try_into().unwrap()) {
            return Err(invalid("WAL payload checksum mismatch"));
        }
        let record: Record =
            serde_json::from_slice(payload).map_err(|_| invalid("invalid WAL record"))?;
        state.update(&record)?;
        offset += end;
    }
    Ok((state, offset))
}

fn checked_directory(path: &Path) -> io::Result<PathBuf> {
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(invalid("parent traversal is not accepted for storage"));
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut current = PathBuf::new();
    for component in absolute.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_reparse(&metadata) => {
                return Err(invalid("storage path contains a link"))
            }
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    fs::create_dir_all(&absolute)?;
    if let Some(parent) = absolute.parent() {
        sync_directory(parent)?;
    }
    Ok(absolute)
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

impl RaftLogReader<TypeConfig> for Store {
    async fn try_get_log_entries<RB: RangeBounds<u64> + Clone + Debug + OptionalSend>(
        &mut self,
        range: RB,
    ) -> Result<Vec<Entry>, StorageError<u64>> {
        let inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        // Filtering avoids BTreeMap's panic for reversed/untrusted ranges.
        Ok(inner
            .state
            .logs
            .iter()
            .filter(|(index, _)| range.contains(*index))
            .map(|(_, entry)| entry.clone())
            .collect())
    }
}

impl RaftLogStorage<TypeConfig> for Store {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> Result<LogState<TypeConfig>, StorageError<u64>> {
        let inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        Ok(LogState {
            last_purged_log_id: inner.state.last_purged,
            last_log_id: inner
                .state
                .logs
                .last_key_value()
                .map(|(_, entry)| entry.log_id)
                .or(inner.state.last_purged),
        })
    }

    async fn get_log_reader(&mut self) -> Self::LogReader {
        self.clone()
    }

    async fn save_vote(&mut self, vote: &Vote<u64>) -> Result<(), StorageError<u64>> {
        self.commit(Record::Vote(*vote)).map(|_| ())
    }

    async fn read_vote(&mut self) -> Result<Option<Vote<u64>>, StorageError<u64>> {
        let inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        Ok(inner.state.vote)
    }

    async fn append<I>(
        &mut self,
        entries: I,
        callback: LogFlushed<TypeConfig>,
    ) -> Result<(), StorageError<u64>>
    where
        I: IntoIterator<Item = Entry> + OptionalSend,
        I::IntoIter: OptionalSend,
    {
        let result = self.commit(Record::Append(entries.into_iter().collect()));
        callback.log_io_completed(if result.is_ok() {
            Ok(())
        } else {
            Err(io::Error::other("WAL append failed"))
        });
        result.map(|_| ())
    }

    async fn truncate(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        self.commit(Record::Truncate(log_id)).map(|_| ())
    }

    async fn purge(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        self.commit(Record::Purge(log_id)).map(|_| ())
    }
}

impl RaftStateMachine<TypeConfig> for Store {
    type SnapshotBuilder = Self;

    async fn applied_state(
        &mut self,
    ) -> Result<(Option<LogId<u64>>, StoredMembership<u64, BasicNode>), StorageError<u64>> {
        let inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        Ok((
            inner.state.applied.last_applied,
            inner.state.applied.membership.clone(),
        ))
    }

    async fn apply<I>(&mut self, entries: I) -> Result<Vec<Response>, StorageError<u64>>
    where
        I: IntoIterator<Item = Entry> + OptionalSend,
        I::IntoIter: OptionalSend,
    {
        self.commit(Record::Apply(entries.into_iter().collect()))
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }

    async fn begin_receiving_snapshot(
        &mut self,
    ) -> Result<Box<Cursor<Vec<u8>>>, StorageError<u64>> {
        Ok(Box::new(Cursor::new(Vec::new())))
    }

    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMeta<u64, BasicNode>,
        snapshot: Box<Cursor<Vec<u8>>>,
    ) -> Result<(), StorageError<u64>> {
        if snapshot.get_ref().len() > MAX_RECORD_BYTES {
            return Err(storage_error(invalid("snapshot byte limit exceeded")));
        }
        let applied: Applied = serde_json::from_slice(snapshot.get_ref())
            .map_err(|_| storage_error(invalid("invalid snapshot")))?;
        self.commit(Record::Install(StoredSnapshot {
            meta: meta.clone(),
            applied,
        }))
        .map(|_| ())
    }

    async fn get_current_snapshot(
        &mut self,
    ) -> Result<Option<Snapshot<TypeConfig>>, StorageError<u64>> {
        let inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        inner
            .state
            .snapshot
            .as_ref()
            .map(snapshot_handle)
            .transpose()
    }
}

// Keep the error type required by the OpenRaft snapshot interfaces.
#[allow(clippy::result_large_err)]
fn snapshot_handle(snapshot: &StoredSnapshot) -> Result<Snapshot<TypeConfig>, StorageError<u64>> {
    let bytes = serde_json::to_vec(&snapshot.applied)
        .map_err(|_| storage_error(invalid("snapshot serialization failed")))?;
    Ok(Snapshot {
        meta: snapshot.meta.clone(),
        snapshot: Box::new(Cursor::new(bytes)),
    })
}

impl RaftSnapshotBuilder<TypeConfig> for Store {
    async fn build_snapshot(&mut self) -> Result<Snapshot<TypeConfig>, StorageError<u64>> {
        let mut inner = lock(&self.0).map_err(storage_error)?;
        inner.backend.check_epoch().map_err(storage_error)?;
        let applied = inner.state.applied.clone();
        let snapshot = StoredSnapshot {
            meta: SnapshotMeta {
                last_log_id: applied.last_applied,
                last_membership: applied.membership.clone(),
                snapshot_id: format!(
                    "snapshot-{}-{}",
                    applied.last_applied.map_or(0, |id| id.index),
                    inner.bytes
                ),
            },
            applied,
        };
        inner
            .commit(Record::Snapshot(snapshot.clone()))
            .map_err(storage_error)?;
        snapshot_handle(&snapshot)
    }
}
