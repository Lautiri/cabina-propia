//! Heartbeat payload: small probe traits over the existing status sources (fakes in tests) and a pure builder.

use std::path::PathBuf;
use std::sync::Arc;

use super::{CameraStatus, HeartbeatRequest, PrinterReport, PrinterState, QueueDepths, RunMode, StatusReport};
use crate::db::Db;
use crate::media::DiskSpace;
use crate::printing::{PrinterBackend, PrinterStatus};

pub trait CameraProbe: Send + Sync {
    fn camera(&self) -> CameraStatus;
}

pub trait PrinterProbe: Send + Sync {
    fn printer(&self) -> PrinterReport;
}

pub trait DiskProbe: Send + Sync {
    /// Free megabytes on the data volume; `None` when unknown.
    fn free_mb(&self) -> Option<u64>;
}

pub trait QueueProbe: Send + Sync {
    fn depths(&self) -> QueueDepths;
}

/// Everything the heartbeat reads, behind traits so the worker is testable without hardware.
#[derive(Clone)]
pub struct Probes {
    pub camera: Arc<dyn CameraProbe>,
    pub printer: Arc<dyn PrinterProbe>,
    pub disk: Arc<dyn DiskProbe>,
    pub queues: Arc<dyn QueueProbe>,
}

/// Plain inputs of the builder.
#[derive(Debug, Clone, PartialEq)]
pub struct HeartbeatInputs {
    pub machine_id: String,
    pub label: String,
    pub app_version: String,
    pub mode: RunMode,
    pub active_event_id: Option<i64>,
    pub uptime_sec: u64,
    pub camera: CameraStatus,
    pub printer: PrinterReport,
    pub disk_free_mb: Option<u64>,
    pub queues: QueueDepths,
    pub last_error: Option<String>,
    pub config_version: u64,
    pub acked_commands: Vec<String>,
}

/// Longest error text sent to the server.
pub const MAX_ERROR_CHARS: usize = 300;

/// Pure: same inputs, same payload. Blank labels/errors are omitted; an unknown disk size is reported as 0.
pub fn build_heartbeat(i: &HeartbeatInputs) -> HeartbeatRequest {
    let label = Some(i.label.trim().to_string()).filter(|l| !l.is_empty());
    let last_error = i.last_error.as_deref().map(str::trim).filter(|e| !e.is_empty()).map(|e| e.chars().take(MAX_ERROR_CHARS).collect());
    HeartbeatRequest {
        machine_id: i.machine_id.clone(),
        label,
        app_version: i.app_version.clone(),
        mode: i.mode,
        active_event_id: i.active_event_id.map(|id| id.to_string()),
        uptime_sec: i.uptime_sec,
        status: StatusReport { camera: i.camera, printer: i.printer.clone(), disk_free_mb: i.disk_free_mb.unwrap_or(0), queues: i.queues, last_error },
        config_version: i.config_version,
        acked_commands: i.acked_commands.clone(),
    }
}

pub fn printer_state(s: PrinterStatus) -> PrinterState {
    match s {
        PrinterStatus::Ready | PrinterStatus::LowInk => PrinterState::Ready,
        PrinterStatus::Offline => PrinterState::Offline,
        PrinterStatus::PaperOut => PrinterState::PaperOut,
        PrinterStatus::PaperJam | PrinterStatus::DoorOpen | PrinterStatus::Error => PrinterState::Error,
        PrinterStatus::Unknown => PrinterState::Unknown,
    }
}

// ---- real probes ----------------------------------------------------------------------------------------

/// Camera state as reported by the guest UI (it owns the preview); a live preview always counts as OK.
pub struct ReportedCamera {
    pub previewing: Arc<dyn Fn() -> bool + Send + Sync>,
    pub reported: Arc<std::sync::Mutex<Option<bool>>>,
}

impl CameraProbe for ReportedCamera {
    fn camera(&self) -> CameraStatus {
        if (self.previewing)() {
            return CameraStatus::Ok;
        }
        match *self.reported.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(true) => CameraStatus::Ok,
            Some(false) => CameraStatus::Error,
            None => CameraStatus::Missing,
        }
    }
}

/// The configured printer (or the system default) through the print backend.
pub struct BackendPrinter {
    pub db: Db,
    pub backend: Arc<dyn PrinterBackend>,
}

impl PrinterProbe for BackendPrinter {
    fn printer(&self) -> PrinterReport {
        let configured = crate::booth::settings::load(&self.db).printer;
        let name = configured.or_else(|| self.backend.list_printers().ok().and_then(|l| l.into_iter().find(|p| p.is_default).map(|p| p.name)));
        let Some(n) = name else { return PrinterReport { name: None, state: PrinterState::Unknown } };
        let state = self.backend.printer_status(&n).map(printer_state).unwrap_or(PrinterState::Unknown);
        PrinterReport { name: Some(n), state }
    }
}

pub struct VolumeDisk {
    pub dir: PathBuf,
    pub disk: Arc<dyn DiskSpace>,
}

impl DiskProbe for VolumeDisk {
    fn free_mb(&self) -> Option<u64> {
        self.disk.free_bytes(&self.dir).map(|b| b / (1024 * 1024))
    }
}

/// Pending work per queue, straight from SQLite.
pub struct DbQueues(pub Db);

impl QueueProbe for DbQueues {
    fn depths(&self) -> QueueDepths {
        let conn = self.0.conn();
        let n = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, u32>(0)).unwrap_or(0);
        QueueDepths {
            print: n("SELECT COUNT(*) FROM print_jobs WHERE state IN ('queued','printing')"),
            uploads: n("SELECT COUNT(*) FROM uploads WHERE state IN ('queued','uploading','completing')"),
            media: n("SELECT COUNT(*) FROM media_jobs WHERE state IN ('queued','encoding')"),
        }
    }
}

#[cfg(test)]
pub mod fakes {
    use super::*;

    pub struct Fixed(pub CameraStatus, pub PrinterReport, pub Option<u64>, pub QueueDepths);

    impl CameraProbe for Fixed {
        fn camera(&self) -> CameraStatus {
            self.0
        }
    }
    impl PrinterProbe for Fixed {
        fn printer(&self) -> PrinterReport {
            self.1.clone()
        }
    }
    impl DiskProbe for Fixed {
        fn free_mb(&self) -> Option<u64> {
            self.2
        }
    }
    impl QueueProbe for Fixed {
        fn depths(&self) -> QueueDepths {
            self.3
        }
    }

    pub fn healthy() -> Probes {
        let f = Arc::new(Fixed(CameraStatus::Ok, PrinterReport { name: Some("DNP".into()), state: PrinterState::Ready }, Some(20_480), QueueDepths { print: 1, uploads: 2, media: 0 }));
        Probes { camera: f.clone(), printer: f.clone(), disk: f.clone(), queues: f }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printing::fake::FakePrinter;

    fn inputs() -> HeartbeatInputs {
        HeartbeatInputs {
            machine_id: "m-1".into(),
            label: "  Lobby ".into(),
            app_version: "0.1.0".into(),
            mode: RunMode::Mirror,
            active_event_id: Some(7),
            uptime_sec: 3600,
            camera: CameraStatus::Ok,
            printer: PrinterReport { name: Some("DNP".into()), state: PrinterState::PaperOut },
            disk_free_mb: Some(4096),
            queues: QueueDepths { print: 2, uploads: 5, media: 1 },
            last_error: None,
            config_version: 4,
            acked_commands: vec!["c1".into()],
        }
    }

    #[test]
    fn builds_the_contract_shape() {
        let v = serde_json::to_value(build_heartbeat(&inputs())).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "machineId": "m-1", "label": "Lobby", "appVersion": "0.1.0", "mode": "mirror", "activeEventId": "7", "uptimeSec": 3600,
                "status": {"camera": "ok", "printer": {"name": "DNP", "state": "paper_out"}, "diskFreeMb": 4096, "queues": {"print": 2, "uploads": 5, "media": 1}},
                "configVersion": 4, "ackedCommands": ["c1"]
            })
        );
    }

    #[test]
    fn omits_blank_label_event_and_error_and_caps_error_length() {
        let mut i = inputs();
        i.label = "   ".into();
        i.active_event_id = None;
        i.last_error = Some("   ".into());
        let v = serde_json::to_value(build_heartbeat(&i)).unwrap();
        assert!(v.get("label").is_none() && v.get("activeEventId").is_none() && v["status"].get("lastError").is_none());
        i.last_error = Some("x".repeat(1000));
        assert_eq!(build_heartbeat(&i).status.last_error.unwrap().chars().count(), MAX_ERROR_CHARS);
    }

    #[test]
    fn unknown_disk_is_zero_and_printer_without_name_omits_it() {
        let mut i = inputs();
        i.disk_free_mb = None;
        i.printer = PrinterReport { name: None, state: PrinterState::Unknown };
        let v = serde_json::to_value(build_heartbeat(&i)).unwrap();
        assert_eq!(v["status"]["diskFreeMb"], 0);
        assert_eq!(v["status"]["printer"], serde_json::json!({"state": "unknown"}));
    }

    #[test]
    fn printer_status_maps_to_the_contract_states() {
        use PrinterStatus as S;
        let m: Vec<_> = [S::Ready, S::LowInk, S::Offline, S::PaperOut, S::PaperJam, S::DoorOpen, S::Error, S::Unknown].into_iter().map(printer_state).collect();
        assert_eq!(
            m,
            [PrinterState::Ready, PrinterState::Ready, PrinterState::Offline, PrinterState::PaperOut, PrinterState::Error, PrinterState::Error, PrinterState::Error, PrinterState::Unknown]
        );
    }

    #[test]
    fn camera_probe_prefers_live_preview_then_the_ui_report() {
        let reported = Arc::new(std::sync::Mutex::new(None));
        let live = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let l = live.clone();
        let probe = ReportedCamera { previewing: Arc::new(move || l.load(std::sync::atomic::Ordering::SeqCst)), reported: reported.clone() };
        assert_eq!(probe.camera(), CameraStatus::Missing);
        *reported.lock().unwrap() = Some(false);
        assert_eq!(probe.camera(), CameraStatus::Error);
        live.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(probe.camera(), CameraStatus::Ok);
    }

    #[test]
    fn backend_printer_probe_reports_the_configured_printer_state() {
        let db = Db::open_in_memory().unwrap();
        let backend = Arc::new(FakePrinter::with_default("Impresora de prueba"));
        let p = BackendPrinter { db, backend }.printer();
        assert_eq!(p.name.as_deref(), Some("Impresora de prueba"));
        assert_eq!(p.state, PrinterState::Ready);
    }

    #[test]
    fn db_queue_probe_counts_only_pending_work() {
        let db = Db::open_in_memory().unwrap();
        {
            let c = db.conn();
            c.execute("INSERT INTO print_jobs (printer, state) VALUES ('P','queued'),('P','printing'),('P','done')", []).unwrap();
            c.execute("INSERT INTO uploads (state) VALUES ('queued'),('done'),('failed')", []).unwrap();
        }
        assert_eq!(DbQueues(db).depths(), QueueDepths { print: 2, uploads: 1, media: 0 });
    }
}
