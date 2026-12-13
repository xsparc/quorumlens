use std::fs::OpenOptions;
use std::io::Write;

use openraft::storage::{RaftLogStorage, RaftLogStorageExt, RaftStateMachine};
use openraft::{CommittedLeaderId, EntryPayload, LogId, RaftLogReader, RaftSnapshotBuilder, Vote};
use quorumlens::storage::{
    ModelDisk, Store, MAX_KEY_BYTES, MAX_LOG_ENTRIES, MAX_VALUE_BYTES, MAX_WAL_BYTES,
};
use quorumlens::types::{Entry, Request};

fn log_id(index: u64) -> LogId<u64> {
    LogId::new(CommittedLeaderId::new(1, 1), index)
}

fn put(index: u64, key: &str, value: &str) -> Entry {
    Entry {
        log_id: log_id(index),
        payload: EntryPayload::Normal(Request {
            key: key.into(),
            value: value.into(),
        }),
    }
}

#[tokio::test]
async fn native_recovery_retains_votes_logs_applied_state_and_previous_values() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store.save_vote(&Vote::new_committed(2, 1)).await.unwrap();
    let entries = vec![put(0, "color", "red"), put(1, "color", "blue")];
    store.blocking_append(entries.clone()).await.unwrap();
    let responses = store.apply(entries).await.unwrap();
    assert_eq!(responses[0].value, None);
    assert_eq!(responses[1].value.as_deref(), Some("red"));
    drop(store);
    let mut recovered = Store::open(directory.path()).unwrap();
    assert_eq!(recovered.get("color").unwrap().as_deref(), Some("blue"));
    assert_eq!(
        recovered.read_vote().await.unwrap(),
        Some(Vote::new_committed(2, 1))
    );
    assert_eq!(
        recovered.get_log_state().await.unwrap().last_log_id,
        Some(log_id(1))
    );
    assert_eq!(recovered.applied_state().await.unwrap().0, Some(log_id(1)));
}

#[tokio::test]
async fn incomplete_tail_is_removed_without_losing_preceding_durable_record() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store.save_vote(&Vote::new_committed(1, 1)).await.unwrap();
    let durable_length = store.wal_bytes().unwrap();
    drop(store);
    let wal = directory.path().join("quorumlens.wal");
    OpenOptions::new()
        .append(true)
        .open(&wal)
        .unwrap()
        .write_all(b"QLR1\x30\x00")
        .unwrap();
    let mut recovered = Store::open(directory.path()).unwrap();
    assert_eq!(recovered.wal_bytes().unwrap(), durable_length);
    assert_eq!(
        recovered.read_vote().await.unwrap(),
        Some(Vote::new_committed(1, 1))
    );
    recovered
        .save_vote(&Vote::new_committed(2, 2))
        .await
        .unwrap();
    drop(recovered);
    assert_eq!(
        Store::open(directory.path())
            .unwrap()
            .read_vote()
            .await
            .unwrap(),
        Some(Vote::new_committed(2, 2))
    );
}

#[tokio::test]
async fn complete_corruption_is_rejected_and_never_repaired_silently() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store.save_vote(&Vote::new_committed(1, 1)).await.unwrap();
    drop(store);
    let wal = directory.path().join("quorumlens.wal");
    let mut bytes = std::fs::read(&wal).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&wal, &bytes).unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert_eq!(std::fs::read(&wal).unwrap(), bytes);
}

#[test]
fn directories_are_exclusively_owned_and_unrelated_files_are_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert!(Store::open(directory.path()).is_err());
    let cloned = store.clone();
    drop(store);
    assert!(Store::open(directory.path()).is_err());
    drop(cloned);
    assert!(Store::open(directory.path()).is_ok());
    let unrelated = tempfile::tempdir().unwrap();
    std::fs::write(unrelated.path().join("notes.txt"), "keep").unwrap();
    assert!(Store::open(unrelated.path()).is_err());
    assert_eq!(
        std::fs::read_to_string(unrelated.path().join("notes.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn truncation_is_durable_and_cannot_remove_applied_data() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store
        .blocking_append(vec![put(0, "x", "one"), put(1, "x", "two")])
        .await
        .unwrap();
    store.apply(vec![put(0, "x", "one")]).await.unwrap();
    assert!(store.truncate(log_id(0)).await.is_err());
    store.truncate(log_id(1)).await.unwrap();
    drop(store);
    let mut store = Store::open(directory.path()).unwrap();
    assert_eq!(store.try_get_log_entries(0..10).await.unwrap().len(), 1);
    assert_eq!(store.get("x").unwrap().as_deref(), Some("one"));
    assert!(store.save_vote(&Vote::new_committed(2, 1)).await.is_ok());
    assert!(store.save_vote(&Vote::new_committed(1, 1)).await.is_err());
}

#[tokio::test]
async fn snapshots_are_recoverable_and_metadata_is_checked() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store
        .blocking_append(vec![put(0, "x", "one")])
        .await
        .unwrap();
    store.apply(vec![put(0, "x", "one")]).await.unwrap();
    let snapshot = store.build_snapshot().await.unwrap();
    drop(store);
    let mut store = Store::open(directory.path()).unwrap();
    let recovered = store.get_current_snapshot().await.unwrap().unwrap();
    assert_eq!(recovered.meta, snapshot.meta);
    assert_eq!(recovered.snapshot.get_ref(), snapshot.snapshot.get_ref());
    let target_directory = tempfile::tempdir().unwrap();
    let mut target = Store::open(target_directory.path()).unwrap();
    let mut wrong_meta = snapshot.meta.clone();
    wrong_meta.last_log_id = Some(log_id(2));
    assert!(target
        .install_snapshot(&wrong_meta, snapshot.snapshot.clone())
        .await
        .is_err());
    target
        .install_snapshot(&snapshot.meta, snapshot.snapshot)
        .await
        .unwrap();
    drop(target);
    assert_eq!(
        Store::open(target_directory.path())
            .unwrap()
            .get("x")
            .unwrap()
            .as_deref(),
        Some("one")
    );
}

#[tokio::test]
async fn modeled_crash_runs_the_same_recovery_and_exposes_early_acknowledgement() {
    for faulty in [false, true] {
        let disk = ModelDisk::new();
        let mut store = Store::open_model(disk.clone()).unwrap();
        store.save_vote(&Vote::new_committed(1, 1)).await.unwrap();
        disk.set_early_ack(faulty).unwrap();
        store
            .blocking_append(vec![put(0, "x", "one")])
            .await
            .unwrap();
        store.apply(vec![put(0, "x", "one")]).await.unwrap();
        assert_eq!(store.get("x").unwrap().as_deref(), Some("one"));
        disk.crash().unwrap();
        assert!(store.get("x").is_err());
        assert!(store.save_vote(&Vote::new_committed(2, 1)).await.is_err());
        let mut recovered = Store::open_model(disk).unwrap();
        assert_eq!(recovered.get("x").unwrap().is_some(), !faulty);
        assert_eq!(
            recovered.read_vote().await.unwrap(),
            Some(Vote::new_committed(1, 1))
        );
    }
}

#[test]
fn preflight_rejects_oversized_inputs() {
    let store = Store::open_model(ModelDisk::new()).unwrap();
    assert!(store.can_accept_put("", "value").is_err());
    assert!(store
        .can_accept_put(&"k".repeat(MAX_KEY_BYTES + 1), "value")
        .is_err());
    assert!(store
        .can_accept_put("key", &"v".repeat(MAX_VALUE_BYTES + 1))
        .is_err());
    assert!(store.can_accept_put("key", "value").is_ok());
}

#[tokio::test]
async fn exhausted_log_rejects_new_work_without_losing_retained_entries() {
    let disk = ModelDisk::new();
    let mut store = Store::open_model(disk.clone()).unwrap();
    let entries: Vec<_> = (0..MAX_LOG_ENTRIES as u64)
        .map(|index| Entry {
            log_id: log_id(index),
            payload: EntryPayload::Blank,
        })
        .collect();
    store.blocking_append(entries).await.unwrap();
    assert!(store.can_accept_put("key", "value").is_err());
    let before = store.wal_bytes().unwrap();
    assert!(store
        .blocking_append(vec![put(MAX_LOG_ENTRIES as u64, "key", "value")])
        .await
        .is_err());
    assert_eq!(store.wal_bytes().unwrap(), before);
    drop(store);
    let mut recovered = Store::open_model(disk).unwrap();
    assert_eq!(
        recovered
            .try_get_log_entries(0..=MAX_LOG_ENTRIES as u64)
            .await
            .unwrap()
            .len(),
        MAX_LOG_ENTRIES
    );
}

#[test]
fn oversized_wal_is_rejected_before_recovery() {
    let directory = tempfile::tempdir().unwrap();
    drop(Store::open(directory.path()).unwrap());
    let path = directory.path().join("quorumlens.wal");
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_WAL_BYTES + 1)
        .unwrap();
    assert!(Store::open(directory.path()).is_err());
}

struct NativeBuilder;

impl openraft::testing::StoreBuilder<quorumlens::types::TypeConfig, Store, Store, tempfile::TempDir>
    for NativeBuilder
{
    async fn build(
        &self,
    ) -> Result<(tempfile::TempDir, Store, Store), openraft::StorageError<u64>> {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        Ok((directory, store.clone(), store))
    }
}

#[test]
fn openraft_storage_contract_suite() {
    openraft::testing::Suite::test_all(NativeBuilder).unwrap();
}

#[tokio::test]
async fn every_torn_apply_prefix_recovers_the_previous_state_and_accepts_retry() {
    let original = tempfile::tempdir().unwrap();
    let mut store = Store::open(original.path()).unwrap();
    let initial = put(0, "sensor", "before");
    let update = put(1, "sensor", "after");
    store.save_vote(&Vote::new_committed(2, 1)).await.unwrap();
    store
        .blocking_append(vec![initial.clone(), update.clone()])
        .await
        .unwrap();
    store.apply(vec![initial]).await.unwrap();
    let boundary = store.wal_bytes().unwrap() as usize;
    store.apply(vec![update.clone()]).await.unwrap();
    drop(store);
    let bytes = std::fs::read(original.path().join("quorumlens.wal")).unwrap();
    assert!(bytes.len() > boundary + 16);
    let scratch = tempfile::tempdir().unwrap();
    let wal = scratch.path().join("quorumlens.wal");
    for end in boundary..=bytes.len() {
        std::fs::write(&wal, &bytes[..end]).unwrap();
        let mut recovered = Store::open(scratch.path()).unwrap();
        let complete = end == bytes.len();
        let expected_end = if complete { end } else { boundary };
        assert_eq!(
            std::fs::read(&wal).unwrap(),
            bytes[..expected_end],
            "cut {end}"
        );
        assert_eq!(
            recovered.read_vote().await.unwrap(),
            Some(Vote::new_committed(2, 1))
        );
        assert_eq!(
            recovered.get_log_state().await.unwrap().last_log_id,
            Some(log_id(1))
        );
        assert_eq!(
            recovered.applied_state().await.unwrap().0,
            Some(log_id(u64::from(complete)))
        );
        assert_eq!(
            recovered.get("sensor").unwrap().as_deref(),
            Some(if complete { "after" } else { "before" })
        );
        if !complete {
            let response = recovered.apply(vec![update.clone()]).await.unwrap();
            assert_eq!(response[0].value.as_deref(), Some("before"));
        }
        drop(recovered);
        let mut reopened = Store::open(scratch.path()).unwrap();
        assert_eq!(reopened.applied_state().await.unwrap().0, Some(log_id(1)));
        assert_eq!(reopened.get("sensor").unwrap().as_deref(), Some("after"));
    }
}

#[tokio::test]
async fn corruption_at_each_byte_of_a_complete_interior_frame_preserves_evidence() {
    let original = tempfile::tempdir().unwrap();
    let mut store = Store::open(original.path()).unwrap();
    store.save_vote(&Vote::new_committed(1, 1)).await.unwrap();
    let start = store.wal_bytes().unwrap() as usize;
    store
        .blocking_append(vec![put(0, "key", "value")])
        .await
        .unwrap();
    let end = store.wal_bytes().unwrap() as usize;
    store.apply(vec![put(0, "key", "value")]).await.unwrap();
    drop(store);
    let wal = original.path().join("quorumlens.wal");
    let intact = std::fs::read(&wal).unwrap();
    assert!(start < end && end < intact.len());
    for position in start..end {
        let mut changed = intact.clone();
        changed[position] ^= 1;
        std::fs::write(&wal, &changed).unwrap();
        assert!(Store::open(original.path()).is_err(), "byte {position}");
        assert_eq!(std::fs::read(&wal).unwrap(), changed);
    }
    std::fs::write(&wal, intact).unwrap();
    assert_eq!(
        Store::open(original.path())
            .unwrap()
            .get("key")
            .unwrap()
            .as_deref(),
        Some("value")
    );
}
