//! Pre-event checklist: design cached, layout valid, printer ready, camera present, disk space.
//! `evaluate` is pure; `gather` reuses the existing status sources.

use std::path::Path;

use serde::Serialize;

use super::cache::{DesignCache, Kind};
use crate::capture::service::CaptureService;
use crate::compositor::layout::load_layouts;
use crate::events::model::Event;
use crate::printing::{PrinterBackend, PrinterStatus};

pub const DISK_OK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const DISK_WARN_BYTES: u64 = 500 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    /// Stable id the UI translates: `design`, `layout`, `printer`, `camera`, `disk`.
    pub id: &'static str,
    pub level: Level,
    /// Stable reason code (`none_assigned`, `not_cached`, `paper_out`, ...), plus optional detail.
    pub reason: &'static str,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checklist {
    pub items: Vec<CheckItem>,
    /// No item failed (warnings do not block going live).
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DesignState {
    NoneAssigned,
    Cached,
    NotCached,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayoutState {
    Valid,
    NotFound,
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PrinterState {
    NotSelected,
    Status(PrinterStatus),
    Unreachable(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CameraState {
    Present,
    /// The configured device is not among the connected ones.
    ConfiguredMissing,
    NoneFound,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckInputs {
    pub design: DesignState,
    pub layout: LayoutState,
    pub printer: PrinterState,
    pub camera: CameraState,
    pub free_bytes: Option<u64>,
}

fn item(id: &'static str, level: Level, reason: &'static str, detail: Option<String>) -> CheckItem {
    CheckItem { id, level, reason, detail }
}

pub fn evaluate(i: &CheckInputs) -> Checklist {
    use Level::*;
    let design = match &i.design {
        DesignState::Cached => item("design", Ok, "cached", None),
        DesignState::NoneAssigned => item("design", Warn, "none_assigned", None),
        DesignState::NotCached => item("design", Fail, "not_cached", None),
    };
    let layout = match &i.layout {
        LayoutState::Valid => item("layout", Ok, "valid", None),
        LayoutState::NotFound => item("layout", Fail, "not_found", None),
        LayoutState::Invalid(m) => item("layout", Fail, "invalid", Some(m.clone())),
    };
    let printer = match &i.printer {
        PrinterState::NotSelected => item("printer", Warn, "not_selected", None),
        PrinterState::Unreachable(m) => item("printer", Fail, "unreachable", Some(m.clone())),
        PrinterState::Status(PrinterStatus::Ready) => item("printer", Ok, "ready", None),
        PrinterState::Status(s) => {
            let (level, reason) = match s {
                PrinterStatus::Offline => (Fail, "offline"),
                PrinterStatus::PaperOut => (Fail, "paper_out"),
                PrinterStatus::PaperJam => (Fail, "paper_jam"),
                PrinterStatus::DoorOpen => (Fail, "door_open"),
                PrinterStatus::Error => (Fail, "error"),
                PrinterStatus::LowInk => (Warn, "low_ink"),
                _ => (Warn, "unknown"),
            };
            item("printer", level, reason, None)
        }
    };
    let camera = match &i.camera {
        CameraState::Present => item("camera", Ok, "present", None),
        CameraState::ConfiguredMissing => item("camera", Fail, "configured_missing", None),
        CameraState::NoneFound => item("camera", Fail, "none_found", None),
        CameraState::Error(m) => item("camera", Fail, "error", Some(m.clone())),
    };
    let disk = match i.free_bytes {
        None => item("disk", Warn, "unknown", None),
        Some(b) if b >= DISK_OK_BYTES => item("disk", Ok, "enough", Some(b.to_string())),
        Some(b) if b >= DISK_WARN_BYTES => item("disk", Warn, "low", Some(b.to_string())),
        Some(b) => item("disk", Fail, "critical", Some(b.to_string())),
    };
    let items = vec![design, layout, printer, camera, disk];
    let ready = items.iter().all(|c| c.level != Fail);
    Checklist { items, ready }
}

pub struct Sources<'a> {
    pub cache: &'a DesignCache,
    pub layouts_dir: Option<&'a Path>,
    pub printer: &'a dyn PrinterBackend,
    pub printer_name: Option<&'a str>,
    pub capture: &'a CaptureService,
    pub camera_id: Option<&'a str>,
    pub free_bytes: Option<u64>,
}

/// Reads the current state of every dependency for `event`.
pub fn gather(event: &Event, s: &Sources<'_>) -> CheckInputs {
    let design = match event.design_remote_id.as_deref() {
        None => DesignState::NoneAssigned,
        Some(id) => {
            let on_disk = event.design_overlay_path.as_deref().is_some_and(|p| Path::new(p).is_file());
            if on_disk || s.cache.entry(id, Kind::Overlay).ok().flatten().is_some() {
                DesignState::Cached
            } else {
                DesignState::NotCached
            }
        }
    };
    let layout = match load_layouts(s.layouts_dir) {
        Err(e) => LayoutState::Invalid(e.to_string()),
        Ok(all) => match all.iter().find(|l| l.id == event.layout_id) {
            None => LayoutState::NotFound,
            Some(l) => l.validate().map_or_else(|e| LayoutState::Invalid(e.to_string()), |()| LayoutState::Valid),
        },
    };
    let printer = match s.printer_name.filter(|n| !n.is_empty()) {
        None => PrinterState::NotSelected,
        Some(name) => s.printer.printer_status(name).map_or_else(|e| PrinterState::Unreachable(e.to_string()), PrinterState::Status),
    };
    let camera = match s.capture.list_cameras() {
        Err(e) => CameraState::Error(e.to_string()),
        Ok(devs) if devs.is_empty() => CameraState::NoneFound,
        Ok(devs) => match s.camera_id.filter(|c| !c.is_empty()) {
            Some(id) if !devs.iter().any(|d| d.id == id) => CameraState::ConfiguredMissing,
            _ => CameraState::Present,
        },
    };
    CheckInputs { design, layout, printer, camera, free_bytes: s.free_bytes }
}

/// Free bytes on the volume holding `path`; `None` when unknown.
#[cfg(windows)]
pub fn free_disk_bytes(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and `free` is a valid out pointer.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None).ok()? };
    Some(free)
}

#[cfg(not(windows))]
pub fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;
    use std::sync::Arc;

    use super::*;
    use crate::capture::fake::{FakeCamera, FakeState};
    use crate::capture::service::CameraFactory;
    use crate::capture::Resolution;
    use crate::db::Db;
    use crate::design_api::cache::tests::TickClock;
    use crate::design_api::fake::fake_png;
    use crate::events::model::EventInput;
    use crate::events::service::EventService;
    use crate::printing::fake::FakePrinter;

    fn all_ok() -> CheckInputs {
        CheckInputs {
            design: DesignState::Cached,
            layout: LayoutState::Valid,
            printer: PrinterState::Status(PrinterStatus::Ready),
            camera: CameraState::Present,
            free_bytes: Some(DISK_OK_BYTES),
        }
    }

    fn level(c: &Checklist, id: &str) -> Level {
        c.items.iter().find(|i| i.id == id).unwrap().level
    }

    #[test]
    fn everything_ok_is_ready() {
        let c = evaluate(&all_ok());
        assert!(c.ready);
        assert_eq!(c.items.iter().map(|i| i.id).collect::<Vec<_>>(), ["design", "layout", "printer", "camera", "disk"]);
        assert!(c.items.iter().all(|i| i.level == Level::Ok));
    }

    #[test]
    fn warnings_do_not_block_but_failures_do() {
        let warn = CheckInputs { design: DesignState::NoneAssigned, printer: PrinterState::Status(PrinterStatus::LowInk), free_bytes: Some(DISK_WARN_BYTES), ..all_ok() };
        let c = evaluate(&warn);
        assert!(c.ready);
        assert_eq!((level(&c, "design"), level(&c, "printer"), level(&c, "disk")), (Level::Warn, Level::Warn, Level::Warn));
        let fail = CheckInputs { design: DesignState::NotCached, ..warn };
        let c = evaluate(&fail);
        assert!(!c.ready);
        assert_eq!(level(&c, "design"), Level::Fail);
    }

    #[test]
    fn each_blocking_condition_fails_with_its_reason() {
        let cases: Vec<(CheckInputs, &str, &str)> = vec![
            (CheckInputs { layout: LayoutState::NotFound, ..all_ok() }, "layout", "not_found"),
            (CheckInputs { layout: LayoutState::Invalid("bad".into()), ..all_ok() }, "layout", "invalid"),
            (CheckInputs { printer: PrinterState::Status(PrinterStatus::PaperOut), ..all_ok() }, "printer", "paper_out"),
            (CheckInputs { printer: PrinterState::Status(PrinterStatus::Offline), ..all_ok() }, "printer", "offline"),
            (CheckInputs { printer: PrinterState::Unreachable("x".into()), ..all_ok() }, "printer", "unreachable"),
            (CheckInputs { camera: CameraState::NoneFound, ..all_ok() }, "camera", "none_found"),
            (CheckInputs { camera: CameraState::ConfiguredMissing, ..all_ok() }, "camera", "configured_missing"),
            (CheckInputs { free_bytes: Some(1024), ..all_ok() }, "disk", "critical"),
        ];
        for (inputs, id, reason) in cases {
            let c = evaluate(&inputs);
            let it = c.items.iter().find(|i| i.id == id).unwrap();
            assert_eq!((it.level, it.reason), (Level::Fail, reason));
            assert!(!c.ready, "{id}/{reason}");
        }
    }

    #[test]
    fn unknown_disk_and_unselected_printer_only_warn() {
        let c = evaluate(&CheckInputs { free_bytes: None, printer: PrinterState::NotSelected, ..all_ok() });
        assert!(c.ready);
        assert_eq!((level(&c, "disk"), level(&c, "printer")), (Level::Warn, Level::Warn));
    }

    struct World {
        db: Db,
        events: EventService,
        cache: DesignCache,
        printer: FakePrinter,
        capture: CaptureService,
        _dir: tempfile::TempDir,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let clock = Arc::new(TickClock(AtomicI64::new(1)));
        let st = FakeState::new(Resolution { width: 640, height: 480 });
        let factory: CameraFactory = Arc::new(move || Box::new(FakeCamera::new(st.clone())));
        World {
            events: EventService::new(db.clone(), clock.clone()),
            cache: DesignCache::new(db.clone(), dir.path().join("dc"), clock),
            printer: FakePrinter::with_default("Impresora"),
            capture: CaptureService::new(factory, db.clone(), dir.path().join("cap")),
            db,
            _dir: dir,
        }
    }

    #[test]
    fn gather_reads_design_layout_printer_and_camera() {
        let w = world();
        let ev = w.events.create(&EventInput { name: "E".into(), layout_id: "10X15-1".into(), ..Default::default() }).unwrap();
        let sources = |w: &World, printer: Option<&'static str>, camera: Option<&'static str>| {
            let ev = w.events.get(ev.id).unwrap();
            gather(&ev, &Sources { cache: &w.cache, layouts_dir: None, printer: &w.printer, printer_name: printer, capture: &w.capture, camera_id: camera, free_bytes: Some(DISK_OK_BYTES) })
        };
        let i = sources(&w, Some("Impresora"), None);
        assert_eq!((i.design.clone(), i.layout.clone(), i.printer.clone()), (DesignState::NoneAssigned, LayoutState::Valid, PrinterState::Status(PrinterStatus::Ready)));
        assert_eq!(i.camera, CameraState::Present);

        w.events.set_design(ev.id, Some("d1"), Some("C:/definitely/missing.png")).unwrap();
        assert_eq!(sources(&w, None, None).design, DesignState::NotCached);
        let entry = w.cache.put("d1", Kind::Overlay, 1, &fake_png("x"), None).unwrap();
        w.events.set_design(ev.id, Some("d1"), Some(&entry.path)).unwrap();
        assert_eq!(sources(&w, None, None).design, DesignState::Cached);

        w.printer.set_status("Impresora", PrinterStatus::PaperOut);
        assert_eq!(sources(&w, Some("Impresora"), None).printer, PrinterState::Status(PrinterStatus::PaperOut));
        assert!(matches!(sources(&w, Some("No existe"), None).printer, PrinterState::Unreachable(_)));
        assert_eq!(sources(&w, None, Some("camera-que-no-esta")).camera, CameraState::ConfiguredMissing);

        w.db.conn().execute("UPDATE events SET layout_id='nope' WHERE id=?1", [ev.id]).unwrap();
        assert_eq!(sources(&w, None, None).layout, LayoutState::NotFound);
    }

    #[test]
    fn end_to_end_blocking_printer_makes_checklist_not_ready() {
        let w = world();
        let ev = w.events.create(&EventInput { name: "E".into(), layout_id: "10X15-1".into(), ..Default::default() }).unwrap();
        w.printer.set_status("Impresora", PrinterStatus::DoorOpen);
        let i = gather(&ev, &Sources { cache: &w.cache, layouts_dir: None, printer: &w.printer, printer_name: Some("Impresora"), capture: &w.capture, camera_id: None, free_bytes: Some(DISK_OK_BYTES) });
        assert!(!evaluate(&i).ready);
    }
}
