//! Drains the SQLite outbox to `/api/fleet/sync`. Replays are safe (the server dedupes by item key), so a lost
//! response only means the same items go out again.

use super::store::Store;
use super::{FleetApi, SyncRequest, MAX_BATCH};
use crate::design_api::{ApiError, CancelToken};

#[derive(Debug, Clone, PartialEq)]
pub enum SyncOutcome {
    /// Nothing due.
    Idle,
    Synced { accepted: usize, rejected: usize, retry: usize },
    /// The batch did not go through; the items are backing off.
    Failed(ApiError),
    /// Credentials problem: retrying right away cannot help, so items keep their attempt budget.
    Blocked(ApiError),
}

fn batch_id() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    format!("b-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// Sends one batch.
pub async fn sync_once(api: &dyn FleetApi, store: &Store, machine_id: &str, cancel: &CancelToken) -> SyncOutcome {
    let items = match store.due(MAX_BATCH) {
        Ok(i) if !i.is_empty() => i,
        Ok(_) => return SyncOutcome::Idle,
        Err(e) => return SyncOutcome::Failed(ApiError::Malformed(e.to_string())),
    };
    let keys: Vec<String> = items.iter().map(|i| i.key.clone()).collect();
    let req = SyncRequest { machine_id: machine_id.to_string(), batch_id: batch_id(), items };
    match api.sync(&req, cancel).await {
        Ok(resp) => {
            let accepted: Vec<String> = resp.accepted.into_iter().filter(|k| keys.contains(k)).collect();
            let rejected: Vec<_> = resp.rejected.into_iter().filter(|r| keys.contains(&r.key) && !accepted.contains(&r.key)).collect();
            let _ = store.mark_sent(&accepted);
            for r in &rejected {
                let _ = store.mark_rejected(&r.key, &r.code);
            }
            // Anything the server did not mention is retried later.
            let unanswered: Vec<String> = keys.into_iter().filter(|k| !accepted.contains(k) && !rejected.iter().any(|r| &r.key == k)).collect();
            let _ = store.mark_failed(&unanswered);
            SyncOutcome::Synced { accepted: accepted.len(), rejected: rejected.len(), retry: unanswered.len() }
        }
        Err(e @ (ApiError::Unauthorized(_) | ApiError::Forbidden(_) | ApiError::NotConfigured | ApiError::Cancelled)) => SyncOutcome::Blocked(e),
        Err(e) => {
            let _ = store.mark_failed(&keys);
            SyncOutcome::Failed(e)
        }
    }
}

/// Sends batches until nothing is due, a batch fails, or `max_batches` is reached (so one tick stays short).
pub async fn drain(api: &dyn FleetApi, store: &Store, machine_id: &str, max_batches: usize, cancel: &CancelToken) -> SyncOutcome {
    let mut last = SyncOutcome::Idle;
    for _ in 0..max_batches {
        let o = sync_once(api, store, machine_id, cancel).await;
        let keep_going = matches!(o, SyncOutcome::Synced { accepted, .. } if accepted > 0);
        if !matches!(o, SyncOutcome::Idle) {
            last = o;
        }
        if !keep_going {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::fake::FakeFleetApi;
    use crate::fleet::store::tests::{item, store};
    use crate::fleet::store::OutboxCounts;

    fn many(n: usize) -> Vec<crate::fleet::store::NewItem> {
        (0..n).map(|i| item(&format!("k{i:04}"))).collect()
    }

    #[tokio::test]
    async fn empty_outbox_makes_no_request() {
        let (s, _) = store();
        let api = FakeFleetApi::new();
        assert_eq!(sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await, SyncOutcome::Idle);
        assert!(api.syncs().is_empty());
    }

    #[tokio::test]
    async fn sends_in_batches_of_at_most_200_and_marks_sent() {
        let (s, _) = store();
        s.enqueue(&many(450), None).unwrap();
        let api = FakeFleetApi::new();
        let o = drain(api.as_ref(), &s, "m1", 10, &CancelToken::new()).await;
        assert_eq!(o, SyncOutcome::Synced { accepted: 50, rejected: 0, retry: 0 });
        let sizes: Vec<usize> = api.syncs().iter().map(|r| r.items.len()).collect();
        assert_eq!(sizes, [200, 200, 50]);
        assert!(api.syncs().iter().all(|r| r.machine_id == "m1" && r.batch_id.starts_with("b-")));
        assert_eq!(s.counts(), OutboxCounts { pending: 0, rejected: 0, sent: 450 });
    }

    #[tokio::test]
    async fn drain_stops_at_the_batch_cap() {
        let (s, _) = store();
        s.enqueue(&many(450), None).unwrap();
        let api = FakeFleetApi::new();
        drain(api.as_ref(), &s, "m", 2, &CancelToken::new()).await;
        assert_eq!(s.counts().pending, 50);
    }

    #[tokio::test]
    async fn rejected_items_are_parked_and_the_rest_accepted() {
        let (s, _) = store();
        s.enqueue(&[item("a"), item("b")], None).unwrap();
        let api = FakeFleetApi::new();
        api.reject_key("b", "invalid");
        let o = sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await;
        assert_eq!(o, SyncOutcome::Synced { accepted: 1, rejected: 1, retry: 0 });
        assert_eq!(s.counts(), OutboxCounts { pending: 0, rejected: 1, sent: 1 });
    }

    #[tokio::test]
    async fn offline_keeps_items_and_backs_off_then_recovers_without_duplicates() {
        let (s, clock) = store();
        s.enqueue(&[item("a"), item("b")], None).unwrap();
        let api = FakeFleetApi::new();
        api.set_offline(true);
        let o = sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await;
        assert!(matches!(o, SyncOutcome::Failed(ApiError::Network(_))));
        assert_eq!(s.counts().pending, 2);
        assert_eq!(sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await, SyncOutcome::Idle, "backing off: no hammering");
        api.set_offline(false);
        clock.0.fetch_add(6_000, std::sync::atomic::Ordering::SeqCst);
        sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await;
        assert_eq!(s.counts(), OutboxCounts { pending: 0, rejected: 0, sent: 2 });
    }

    #[tokio::test]
    async fn a_lost_response_resends_the_same_keys_and_the_server_dedupes() {
        let (s, clock) = store();
        s.enqueue(&[item("a")], None).unwrap();
        let api = FakeFleetApi::new();
        api.lose_sync_response(true);
        assert!(matches!(sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await, SyncOutcome::Failed(ApiError::Timeout)));
        api.lose_sync_response(false);
        clock.0.fetch_add(6_000, std::sync::atomic::Ordering::SeqCst);
        sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await;
        let sent: Vec<&str> = api.syncs().iter().flat_map(|r| r.items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>()).map(|k| if k == "a" { "a" } else { "?" }).collect();
        assert_eq!(sent, ["a", "a"]);
        assert_eq!(api.stored_keys().len(), 1, "idempotent on the server");
        assert_eq!(s.counts().sent, 1);
    }

    #[tokio::test]
    async fn unanswered_items_are_retried_not_lost() {
        struct Silent;
        #[async_trait::async_trait]
        impl FleetApi for Silent {
            async fn heartbeat(&self, _: &crate::fleet::HeartbeatRequest, _: &CancelToken) -> Result<crate::fleet::HeartbeatResponse, ApiError> {
                unreachable!()
            }
            async fn sync(&self, _: &SyncRequest, _: &CancelToken) -> Result<crate::fleet::SyncResponse, ApiError> {
                Ok(Default::default())
            }
        }
        let (s, _) = store();
        s.enqueue(&[item("a")], None).unwrap();
        let o = sync_once(&Silent, &s, "m", &CancelToken::new()).await;
        assert_eq!(o, SyncOutcome::Synced { accepted: 0, rejected: 0, retry: 1 });
        assert_eq!(s.counts().pending, 1);
        assert_eq!(s.next_due_in_ms(), Some(5_000));
    }

    #[tokio::test]
    async fn auth_failures_block_without_burning_attempts() {
        let (s, _) = store();
        s.enqueue(&[item("a")], None).unwrap();
        let api = FakeFleetApi::new();
        api.fail_with(Some(ApiError::Forbidden("otra clave".into())));
        assert!(matches!(sync_once(api.as_ref(), &s, "m", &CancelToken::new()).await, SyncOutcome::Blocked(ApiError::Forbidden(_))));
        assert_eq!(s.next_due_in_ms(), Some(0), "still due: attempts untouched");
    }
}
