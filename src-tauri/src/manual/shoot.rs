//! Operator-run shoot: the same pipeline as a guest session (capture burst -> compose -> optional print -> upload),
//! recorded as a `manual` session so stats can tell attended shoots apart. The operator countdown is the UI's job.

use serde::{Deserialize, Serialize};

use crate::capture::service::CaptureService;
use crate::compositor::grading::Grading;
use crate::compositor::render::{ComposeOptions, TextItem};
use crate::compositor::service::{ComposeRequest, CompositionService};
use crate::db::Db;
use crate::events::service::{EventService, FinishSession, SessionOutcome};
use crate::printing::queue::PrintQueue;
use crate::uploads::queue::UploadQueue;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShootRequest {
    pub layout_id: String,
    pub shots: u32,
    pub interval_ms: u64,
    pub device_id: Option<String>,
    /// 0 = do not print.
    pub print_copies: u32,
    pub printer: Option<String>,
    pub grading: Option<Grading>,
    pub overlay_path: Option<String>,
    pub texts: Vec<TextItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ShootPrint {
    Skipped,
    Queued { job_id: i64 },
    /// The event print limit refused it; the operator can reprint with an override from the gallery.
    LimitReached,
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShootResult {
    pub session_id: i64,
    pub composition_id: i64,
    pub capture_ids: Vec<i64>,
    pub print: ShootPrint,
}

#[derive(Debug, thiserror::Error)]
pub enum ShootError {
    #[error("camera: {0}")]
    Camera(String),
    #[error("compose: {0}")]
    Compose(String),
    #[error("session: {0}")]
    Session(String),
}

pub struct ShootDeps<'a> {
    pub db: &'a Db,
    pub capture: &'a CaptureService,
    pub compositions: &'a CompositionService,
    pub events: &'a EventService,
    pub printing: Option<&'a PrintQueue>,
    pub uploads: Option<&'a UploadQueue>,
}

/// Blocking: call from a worker thread.
pub fn shoot(d: &ShootDeps<'_>, req: &ShootRequest) -> Result<ShootResult, ShootError> {
    let session = d.events.start_session_as("manual").map_err(|e| ShootError::Session(e.to_string()))?;
    let finish = |outcome, kind: Option<&str>, shots: u32, printed: u32| {
        let _ = d.events.finish_session(
            session.id,
            &FinishSession { outcome, error_kind: kind.map(str::to_string), shots_taken: shots, retakes: 0, printed_copies: printed },
        );
    };
    // A saved template may need more photos than the console asked for.
    let needed = match d.compositions.template_photo_count(session.event_id) {
        Ok(n) => n.unwrap_or(0) as u32,
        Err(e) => {
            finish(SessionOutcome::Error, Some("compose"), 0, 0);
            return Err(ShootError::Compose(e.to_string()));
        }
    };
    let shots = req.shots.max(needed).max(1);
    let captures = match d.capture.capture_burst(req.device_id.as_deref(), session.event_id, shots, req.interval_ms) {
        Ok(c) => c,
        Err(e) => {
            finish(SessionOutcome::Error, Some("camera"), 0, 0);
            return Err(ShootError::Camera(e.to_string()));
        }
    };
    let capture_ids: Vec<i64> = captures.iter().map(|c| c.id).collect();
    for id in &capture_ids {
        let _ = d.db.conn().execute("UPDATE captures SET session_id = ?1 WHERE id = ?2", [session.id, *id]);
    }
    let compose = ComposeRequest {
        layout_id: req.layout_id.clone(),
        capture_ids: capture_ids.clone(),
        overlay_path: req.overlay_path.clone(),
        texts: req.texts.clone(),
        options: ComposeOptions { grading: req.grading.unwrap_or_default(), ..Default::default() },
        event_id: session.event_id,
        session_id: Some(session.id),
        source: Some("manual".into()),
        parent_id: None,
    };
    let record = match d.compositions.compose_strip(&compose) {
        Ok(r) => r,
        Err(e) => {
            finish(SessionOutcome::Error, Some("compose"), shots, 0);
            return Err(ShootError::Compose(e.to_string()));
        }
    };
    if let Some(u) = d.uploads
        && let Err(e) = u.auto_enqueue_strip(record.id)
    {
        eprintln!("manual shoot: could not queue the strip upload: {e}");
    }
    let print = match (req.print_copies, d.printing) {
        (0, _) | (_, None) => ShootPrint::Skipped,
        (copies, Some(q)) => match q.enqueue(record.id, req.printer.as_deref(), copies) {
            Ok(r) => ShootPrint::Queued { job_id: r.job.id },
            Err(crate::printing::queue::QueueError::EventLimit(_) | crate::printing::queue::QueueError::CopiesLimit { .. }) => ShootPrint::LimitReached,
            Err(e) => ShootPrint::Failed { message: e.to_string() },
        },
    };
    let printed = if matches!(print, ShootPrint::Queued { .. }) { req.print_copies } else { 0 };
    finish(SessionOutcome::Completed, None, shots, printed);
    Ok(ShootResult { session_id: session.id, composition_id: record.id, capture_ids, print })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fake::{FakeCamera, FakeState};
    use crate::capture::service::CameraFactory;
    use crate::capture::Resolution;
    use crate::printing::fake::FakePrinter;
    use crate::printing::queue::{QueueConfig, SystemClock};
    use std::sync::Arc;

    struct Fx {
        db: Db,
        capture: Arc<CaptureService>,
        comps: CompositionService,
        events: Arc<EventService>,
        queue: PrintQueue,
        _dir: tempfile::TempDir,
    }

    fn fx(max_prints: Option<u32>) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let st = FakeState::new(Resolution { width: 640, height: 480 });
        let factory: CameraFactory = Arc::new(move || Box::new(FakeCamera::new(st.clone())));
        let capture = Arc::new(CaptureService::new(factory, db.clone(), dir.path().join("caps")));
        let comps = CompositionService::new(db.clone(), dir.path().join("out"), None);
        let events = Arc::new(EventService::new(db.clone(), Arc::new(SystemClock)));
        let queue = PrintQueue::new(db.clone(), Arc::new(FakePrinter::with_default("P")), Arc::new(SystemClock), QueueConfig::default());
        db.conn().execute("INSERT INTO events (name, status, max_prints) VALUES ('e', 'active', ?1)", [max_prints]).unwrap();
        Fx { db, capture, comps, events, queue, _dir: dir }
    }

    fn deps(f: &Fx) -> ShootDeps<'_> {
        ShootDeps { db: &f.db, capture: &f.capture, compositions: &f.comps, events: &f.events, printing: Some(&f.queue), uploads: None }
    }

    fn req(copies: u32) -> ShootRequest {
        ShootRequest { layout_id: "10X15-1".into(), shots: 3, print_copies: copies, ..Default::default() }
    }

    #[test]
    fn a_manual_shoot_runs_the_full_pipeline_tagged_as_a_manual_session() {
        let f = fx(None);
        let r = shoot(&deps(&f), &req(2)).unwrap();
        assert_eq!(r.capture_ids.len(), 3);
        assert!(matches!(r.print, ShootPrint::Queued { .. }));
        let conn = f.db.conn();
        let (source, outcome, shots, printed, ev): (String, String, i64, i64, Option<i64>) = conn
            .query_row("SELECT source, outcome, shots_taken, printed_copies, event_id FROM sessions WHERE id = ?1", [r.session_id], |x| {
                Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?))
            })
            .unwrap();
        assert_eq!((source.as_str(), outcome.as_str(), shots, printed, ev), ("manual", "completed", 3, 2, Some(1)));
        let linked: i64 = conn.query_row("SELECT COUNT(*) FROM captures WHERE session_id = ?1", [r.session_id], |x| x.get(0)).unwrap();
        assert_eq!(linked, 3, "every capture knows its session (so the operator can swap photos later)");
        let (csrc, csess): (String, Option<i64>) =
            conn.query_row("SELECT source, session_id FROM compositions WHERE id = ?1", [r.composition_id], |x| Ok((x.get(0)?, x.get(1)?))).unwrap();
        assert_eq!((csrc.as_str(), csess), ("manual", Some(r.session_id)));
        let jobs: i64 = conn.query_row("SELECT COUNT(*) FROM print_jobs WHERE composition_id = ?1 AND copies = 2", [r.composition_id], |x| x.get(0)).unwrap();
        assert_eq!(jobs, 1);
    }

    #[test]
    fn a_manual_shoot_takes_at_least_the_photos_of_the_saved_template() {
        let mut f = fx(None);
        let store = Arc::new(crate::compositor::template_store::TemplateStore::new(f.db.clone(), f._dir.path().join("assets")));
        f.comps = CompositionService::new(f.db.clone(), f._dir.path().join("out"), None).with_templates(store.clone());
        store.save(1, &crate::compositor::template::default_template()).unwrap();
        let r = shoot(&deps(&f), &ShootRequest { layout_id: "10X15-1".into(), shots: 1, ..Default::default() }).unwrap();
        assert_eq!(r.capture_ids.len(), 3);
    }

    #[test]
    fn a_print_limit_never_fails_the_shoot() {
        let f = fx(Some(1));
        let r = shoot(&deps(&f), &req(2)).unwrap();
        assert_eq!(r.print, ShootPrint::LimitReached);
        let printed: i64 = f.db.conn().query_row("SELECT printed_copies FROM sessions WHERE id = ?1", [r.session_id], |x| x.get(0)).unwrap();
        assert_eq!(printed, 0);
    }

    #[test]
    fn zero_copies_skips_printing_and_a_bad_layout_marks_the_session_as_errored() {
        let f = fx(None);
        assert_eq!(shoot(&deps(&f), &req(0)).unwrap().print, ShootPrint::Skipped);
        let err = shoot(&deps(&f), &ShootRequest { layout_id: "nope".into(), shots: 1, ..Default::default() }).unwrap_err();
        assert!(matches!(err, ShootError::Compose(_)));
        let (outcome, kind): (String, Option<String>) =
            f.db.conn().query_row("SELECT outcome, error_kind FROM sessions ORDER BY id DESC LIMIT 1", [], |x| Ok((x.get(0)?, x.get(1)?))).unwrap();
        assert_eq!((outcome.as_str(), kind.as_deref()), ("error", Some("compose")));
    }
}
