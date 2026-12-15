//! The fleet agent: one `tick` = scan local changes into the outbox, heartbeat, apply config / commands, drain
//! the outbox. A dedicated worker thread (own runtime) runs ticks on a jittered interval with exponential backoff
//! while offline. Nothing here is awaited by the guest flow.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::commands::{self, CommandActions, GuestLock};
use super::config;
use super::outbox::{self, SyncOutcome};
use super::payload::{build_heartbeat, HeartbeatInputs, Probes};
use super::producers;
use super::schedule::{heartbeat_delay_ms, random_unit};
use super::store::{OutboxCounts, Store};
use super::{FleetProvider, RunMode};
use crate::db::Db;
use crate::design_api::{ApiError, CancelToken};
use crate::events::service::EventService;

/// Batches sent per tick, so a big backlog cannot starve the next heartbeat.
const MAX_BATCHES_PER_TICK: usize = 5;
/// Delivered items are kept this long so late replays still dedupe locally.
const KEEP_SENT_MS: i64 = 7 * 24 * 3_600_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetStatus {
    pub machine_id: String,
    pub label: String,
    pub configured: bool,
    pub mode: RunMode,
    pub last_heartbeat_at: Option<i64>,
    /// Stable error code of the last failed heartbeat / sync (`network`, `unauthorized`, ...).
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub outbox: OutboxCounts,
    pub guest_locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TickReport {
    pub queued: usize,
    pub heartbeat_ok: bool,
    pub applied_config: bool,
    pub commands_run: usize,
    pub sync: SyncOutcome,
}

#[derive(Default)]
struct Inner {
    failures: u32,
    configured: bool,
    last_heartbeat_at: Option<i64>,
    last_error: Option<String>,
}

pub struct FleetAgent {
    db: Db,
    store: Store,
    provider: Arc<dyn FleetProvider>,
    probes: Probes,
    actions: Arc<dyn CommandActions>,
    events: Arc<EventService>,
    pub lock: GuestLock,
    app_version: String,
    started: Instant,
    /// Set by the UI (it alone knows about manual mode); otherwise derived from the settings and the active event.
    mode: Mutex<Option<RunMode>>,
    reported_error: Mutex<Option<String>>,
    inner: Mutex<Inner>,
    wake: (Mutex<bool>, Condvar),
}

impl FleetAgent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(db: Db, store: Store, provider: Arc<dyn FleetProvider>, probes: Probes, actions: Arc<dyn CommandActions>, events: Arc<EventService>, lock: GuestLock, app_version: &str) -> Self {
        Self {
            db,
            store,
            provider,
            probes,
            actions,
            events,
            lock,
            app_version: app_version.to_string(),
            started: Instant::now(),
            mode: Mutex::new(None),
            reported_error: Mutex::new(None),
            inner: Mutex::new(Inner { configured: true, ..Inner::default() }),
            wake: (Mutex::new(false), Condvar::new()),
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn set_mode(&self, mode: Option<RunMode>) {
        *self.mode.lock().unwrap_or_else(|p| p.into_inner()) = mode;
    }

    pub fn mode(&self) -> RunMode {
        let reported = *self.mode.lock().unwrap_or_else(|p| p.into_inner());
        reported.unwrap_or_else(|| derive_mode(&self.db, self.events.active_id().is_some()))
    }

    pub fn set_last_error(&self, err: Option<String>) {
        *self.reported_error.lock().unwrap_or_else(|p| p.into_inner()) = err;
    }

    /// Asks the worker to run a tick now (e.g. an event just closed).
    pub fn wake_now(&self) {
        let (m, cv) = &self.wake;
        *m.lock().unwrap_or_else(|p| p.into_inner()) = true;
        cv.notify_all();
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> FleetStatus {
        let i = self.inner();
        FleetStatus {
            machine_id: self.store.machine_id().unwrap_or_default(),
            label: self.store.label(),
            configured: i.configured,
            mode: self.mode(),
            last_heartbeat_at: i.last_heartbeat_at,
            last_error: i.last_error.clone(),
            consecutive_failures: i.failures,
            outbox: self.store.counts(),
            guest_locked: self.lock.is_locked(),
        }
    }

    /// Delay before the next tick.
    pub fn next_delay_ms(&self, jitter: f64) -> u64 {
        heartbeat_delay_ms(self.inner().failures, jitter)
    }

    fn heartbeat_request(&self, machine_id: &str) -> super::HeartbeatRequest {
        build_heartbeat(&HeartbeatInputs {
            machine_id: machine_id.to_string(),
            label: self.store.label(),
            app_version: self.app_version.clone(),
            mode: self.mode(),
            active_event_id: self.events.active_id(),
            uptime_sec: self.started.elapsed().as_secs(),
            camera: self.probes.camera.camera(),
            printer: self.probes.printer.printer(),
            disk_free_mb: self.probes.disk.free_mb(),
            queues: self.probes.queues.depths(),
            last_error: self.reported_error.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            config_version: self.store.config_version(),
            acked_commands: self.store.pending_acks(),
        })
    }

    fn record(&self, ok: bool, err: Option<&ApiError>) {
        let mut i = self.inner();
        i.configured = !matches!(err, Some(ApiError::NotConfigured));
        if ok {
            i.failures = 0;
            i.last_error = None;
            i.last_heartbeat_at = Some(self.store.now_ms());
        } else {
            // Not being configured is a steady state, not an outage: keep the heartbeat cadence relaxed but not exponential.
            if !matches!(err, Some(ApiError::NotConfigured)) {
                i.failures = i.failures.saturating_add(1);
            }
            i.last_error = err.map(|e| e.code().to_string());
        }
    }

    pub async fn tick(&self, cancel: &CancelToken) -> TickReport {
        // Local first: queueing never needs the network.
        let queued = producers::scan_all(&self.store, &self.db).unwrap_or(0);
        let mut report = TickReport { queued, heartbeat_ok: false, applied_config: false, commands_run: 0, sync: SyncOutcome::Idle };
        let Ok(machine_id) = self.store.machine_id() else { return report };
        let api = match self.provider.api() {
            Ok(a) => a,
            Err(e) => {
                self.record(false, Some(&e));
                return report;
            }
        };
        let req = self.heartbeat_request(&machine_id);
        let resp = match api.heartbeat(&req, cancel).await {
            Ok(r) => r,
            Err(e) => {
                self.record(false, Some(&e));
                return report;
            }
        };
        report.heartbeat_ok = true;
        let _ = self.store.clear_acks(&req.acked_commands);
        if let Some(cfg) = &resp.config {
            report.applied_config = config::apply_remote(&self.db, &self.store, cfg).is_some();
        }
        report.commands_run = commands::execute(&self.store, &self.lock, self.actions.as_ref(), &resp.commands)
            .await
            .iter()
            .filter(|r| matches!(r, commands::CommandResult::Done(_)))
            .count();

        report.sync = outbox::drain(api.as_ref(), &self.store, &machine_id, MAX_BATCHES_PER_TICK, cancel).await;
        let _ = self.store.prune_sent(KEEP_SENT_MS);
        self.record(true, None);
        if let SyncOutcome::Failed(e) | SyncOutcome::Blocked(e) = &report.sync {
            self.inner().last_error = Some(e.code().to_string());
        }
        report
    }
}

/// Without a UI report: no active event means idle, otherwise the configured guest experience.
pub fn derive_mode(db: &Db, has_active_event: bool) -> RunMode {
    if !has_active_event {
        return RunMode::Idle;
    }
    match crate::booth::settings::load(db).mode {
        crate::booth::mirror::AppMode::Booth => RunMode::Booth,
        crate::booth::mirror::AppMode::Mirror => RunMode::Mirror,
    }
}

/// Worker thread owning the tick loop.
pub struct FleetWorker {
    stop: Arc<AtomicBool>,
    agent: Arc<FleetAgent>,
    handle: Option<JoinHandle<()>>,
}

impl FleetWorker {
    pub fn spawn(agent: Arc<FleetAgent>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (stop, agent) = (stop.clone(), agent.clone());
            std::thread::Builder::new().name("fleet-worker".into()).spawn(move || worker_loop(&agent, &stop)).expect("spawn fleet worker")
        };
        Self { stop, agent, handle: Some(handle) }
    }
}

impl Drop for FleetWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.agent.wake_now();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn worker_loop(agent: &FleetAgent, stop: &AtomicBool) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("fleet worker: cannot start runtime: {e}");
            return;
        }
    };
    // Let the app finish booting before the first network call.
    sleep_or_wake(agent, stop, 3_000);
    while !stop.load(Ordering::SeqCst) {
        let cancel = CancelToken::new();
        rt.block_on(agent.tick(&cancel));
        sleep_or_wake(agent, stop, agent.next_delay_ms(random_unit()));
    }
}

fn sleep_or_wake(agent: &FleetAgent, stop: &AtomicBool, ms: u64) {
    let (m, cv) = &agent.wake;
    let guard = m.lock().unwrap_or_else(|p| p.into_inner());
    let (mut woken, _) = cv.wait_timeout_while(guard, Duration::from_millis(ms), |w| !*w && !stop.load(Ordering::SeqCst)).unwrap_or_else(|p| p.into_inner());
    *woken = false;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;

    use serde_json::json;

    use super::*;
    use crate::fleet::commands::tests::Recorder;
    use crate::fleet::fake::{response, FakeFleetApi, FakeProvider};
    use crate::fleet::payload::fakes::healthy;
    use crate::fleet::store::tests::ManualClock;
    use crate::fleet::RemoteConfig;

    struct Unconfigured;
    impl FleetProvider for Unconfigured {
        fn api(&self) -> Result<Arc<dyn crate::fleet::FleetApi>, ApiError> {
            Err(ApiError::NotConfigured)
        }
    }

    struct Rig {
        agent: FleetAgent,
        api: Arc<FakeFleetApi>,
        db: Db,
        clock: Arc<ManualClock>,
        rec: Arc<Recorder>,
    }

    fn rig_with(provider: Arc<dyn FleetProvider>, api: Arc<FakeFleetApi>) -> Rig {
        let db = Db::open_in_memory().unwrap();
        let clock = Arc::new(ManualClock(AtomicI64::new(1_767_225_600_000)));
        let store = Store::new(db.clone(), clock.clone());
        let events = Arc::new(EventService::new(db.clone(), clock.clone()));
        let rec = Arc::new(Recorder::default());
        let agent = FleetAgent::new(db.clone(), store, provider, healthy(), rec.clone(), events, GuestLock::load(db.clone()), "0.1.0");
        Rig { agent, api, db, clock, rec }
    }

    fn rig() -> Rig {
        let api = FakeFleetApi::new();
        rig_with(Arc::new(FakeProvider(api.clone())), api)
    }

    #[tokio::test]
    async fn heartbeat_reports_the_machine_status_without_secrets() {
        let r = rig();
        r.agent.set_mode(Some(RunMode::Booth));
        r.agent.store().set_label("Lobby").unwrap();
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert!(rep.heartbeat_ok);
        let hb = &r.api.heartbeats()[0];
        assert_eq!((hb.mode, hb.label.as_deref(), hb.app_version.as_str()), (RunMode::Booth, Some("Lobby"), "0.1.0"));
        assert_eq!((hb.status.queues.print, hb.status.queues.uploads, hb.status.disk_free_mb), (1, 2, 20_480));
        let text = serde_json::to_string(hb).unwrap();
        for forbidden in ["pin", "apiKey", "path", "calibration", "Bearer"] {
            assert!(!text.to_lowercase().contains(&forbidden.to_lowercase()), "{forbidden} leaked: {text}");
        }
        assert_eq!(r.agent.status().last_error, None);
    }

    #[tokio::test]
    async fn config_is_applied_via_allowlist_and_its_version_reported_next_time() {
        let r = rig();
        r.api.push_response(response(Some(RemoteConfig { version: 5, settings: json!({"copies": 4, "printer": "Evil"}) }), vec![]));
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert!(rep.applied_config);
        assert_eq!(crate::booth::settings::load(&r.db).copies, 4);
        assert_eq!(crate::booth::settings::load(&r.db).printer, None);
        r.agent.tick(&CancelToken::new()).await;
        assert_eq!(r.api.heartbeats()[1].config_version, 5);
    }

    #[tokio::test]
    async fn commands_run_once_and_are_acked_in_the_next_heartbeat_only() {
        let r = rig();
        r.api.push_response(response(None, vec![("c1", "flush_uploads"), ("c2", "lock_guest_flow")]));
        r.api.push_response(response(None, vec![("c1", "flush_uploads")])); // redelivered before the server saw the ack
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert_eq!(rep.commands_run, 2);
        assert!(r.agent.lock.is_locked() && r.agent.status().guest_locked);
        r.agent.tick(&CancelToken::new()).await;
        r.agent.tick(&CancelToken::new()).await;
        let hbs = r.api.heartbeats();
        assert!(hbs[0].acked_commands.is_empty());
        assert_eq!(hbs[1].acked_commands, ["c1", "c2"]);
        assert!(hbs[2].acked_commands.is_empty(), "acks are sent once the heartbeat got through");
        assert_eq!(r.rec.flushes.load(Ordering::SeqCst), 1, "redelivered command is not run twice");
    }

    #[tokio::test]
    async fn a_failed_heartbeat_keeps_the_acks_for_the_retry() {
        let r = rig();
        r.api.push_response(response(None, vec![("c1", "flush_uploads")]));
        r.agent.tick(&CancelToken::new()).await;
        r.api.set_offline(true);
        r.agent.tick(&CancelToken::new()).await;
        r.api.set_offline(false);
        r.agent.tick(&CancelToken::new()).await;
        let hbs = r.api.heartbeats();
        assert_eq!((hbs[1].acked_commands.clone(), hbs[2].acked_commands.clone()), (vec!["c1".to_string()], vec!["c1".to_string()]));
    }

    #[tokio::test]
    async fn changes_flow_from_sqlite_to_the_server_and_offline_ticks_keep_queueing() {
        let r = rig();
        r.db.conn().execute("INSERT INTO events (id, name, updated_at) VALUES (1, 'Boda', '2026-01-01 00:00:00')", []).unwrap();
        r.api.set_offline(true);
        r.clock.0.fetch_add(10_000, Ordering::SeqCst);
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert!(!rep.heartbeat_ok && rep.queued == 1, "queued locally while offline");
        assert_eq!(r.agent.status().outbox.pending, 1);
        assert_eq!(r.agent.status().last_error.as_deref(), Some("network"));
        r.api.set_offline(false);
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert_eq!(rep.sync, SyncOutcome::Synced { accepted: 1, rejected: 0, retry: 0 });
        assert_eq!(r.api.stored_keys().len(), 1);
        assert_eq!(r.agent.status().outbox, OutboxCounts { pending: 0, rejected: 0, sent: 1 });
        assert_eq!(r.agent.status().last_error, None);
    }

    #[tokio::test]
    async fn outages_stretch_the_heartbeat_interval_and_recovery_resets_it() {
        let r = rig();
        assert_eq!(r.agent.next_delay_ms(0.0), 30_000);
        r.api.set_offline(true);
        r.agent.tick(&CancelToken::new()).await;
        r.agent.tick(&CancelToken::new()).await;
        assert_eq!(r.agent.next_delay_ms(0.0), 120_000);
        assert_eq!(r.agent.status().consecutive_failures, 2);
        r.api.set_offline(false);
        r.agent.tick(&CancelToken::new()).await;
        assert_eq!(r.agent.next_delay_ms(0.0), 30_000);
    }

    #[tokio::test]
    async fn unconfigured_api_is_a_quiet_steady_state() {
        let r = rig_with(Arc::new(Unconfigured), FakeFleetApi::new());
        r.db.conn().execute("INSERT INTO events (id, name, updated_at) VALUES (1, 'x', '2026-01-01 00:00:00')", []).unwrap();
        r.clock.0.fetch_add(10_000, Ordering::SeqCst);
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert!(!rep.heartbeat_ok && rep.queued == 1, "still queues for when the panel gets configured");
        let st = r.agent.status();
        assert!(!st.configured);
        assert_eq!((st.consecutive_failures, st.last_error.as_deref()), (0, Some("not_configured")));
        assert_eq!(r.agent.next_delay_ms(0.0), 30_000);
    }

    #[tokio::test]
    async fn rejected_credentials_surface_as_status_not_as_a_crash() {
        let r = rig();
        r.api.fail_with(Some(ApiError::Forbidden("otra clave".into())));
        let rep = r.agent.tick(&CancelToken::new()).await;
        assert!(!rep.heartbeat_ok);
        assert_eq!(r.agent.status().last_error.as_deref(), Some("forbidden"));
    }

    #[test]
    fn mode_is_derived_until_the_ui_reports_it() {
        let r = rig();
        assert_eq!(r.agent.mode(), RunMode::Idle, "no active event");
        r.db.conn().execute("INSERT INTO events (id, name, status) VALUES (1, 'x', 'active')", []).unwrap();
        assert_eq!(r.agent.mode(), RunMode::Booth);
        let mut s = crate::booth::settings::load(&r.db);
        s.mode = crate::booth::mirror::AppMode::Mirror;
        crate::booth::settings::save(&r.db, &s).unwrap();
        assert_eq!(r.agent.mode(), RunMode::Mirror);
        r.agent.set_mode(Some(RunMode::Manual));
        assert_eq!(r.agent.status().mode, RunMode::Manual);
        r.agent.set_mode(None);
        assert_eq!(r.agent.mode(), RunMode::Mirror);
    }

    #[test]
    fn worker_starts_ticks_and_stops_promptly() {
        let r = rig();
        let (agent, api) = (Arc::new(r.agent), r.api);
        let w = FleetWorker::spawn(agent.clone());
        let t = Instant::now();
        while api.heartbeats().is_empty() && t.elapsed() < Duration::from_secs(10) {
            agent.wake_now();
            std::thread::sleep(Duration::from_millis(50));
        }
        let t = Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
