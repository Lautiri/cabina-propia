pub mod booth;
pub mod capture;
pub mod commands;
pub mod compositor;
pub mod db;
pub mod design_api;
pub mod events;
pub mod fleet;
pub mod manual;
pub mod media;
pub mod printing;
pub mod state;
pub mod trigger;
pub mod uploads;

use tauri::Manager;

use crate::capture::service::CameraFactory;
use crate::db::Db;
use crate::state::AppState;

/// Set to run without hardware: two-color test frames instead of the real camera.
const FAKE_CAMERA_ENV: &str = "CABINA_FAKE_CAMERA";

fn camera_factory() -> CameraFactory {
    #[cfg(any(windows, target_os = "macos"))]
    if std::env::var_os(FAKE_CAMERA_ENV).is_none() {
        return state::hardware_camera_factory();
    }
    fake_camera_factory()
}

fn fake_camera_factory() -> CameraFactory {
    use crate::capture::fake::{FakeCamera, FakeState};
    let st = FakeState::new(crate::capture::Resolution { width: 1920, height: 1080 });
    std::sync::Arc::new(move || Box::new(FakeCamera::new(st.clone())))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db = Db::open(&data_dir.join("cabina.db"))?;
            app.manage(AppState::new(
                db,
                camera_factory(),
                state::default_printer_backend(),
                data_dir.join("captures"),
                data_dir.join("compositions"),
                data_dir.join("layouts"),
                data_dir.join("design_cache"),
                data_dir.join("media"),
                design_api::secret::default_secret_store(),
            ));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::camera::list_cameras,
            commands::camera::start_preview,
            commands::camera::preview_ack,
            commands::camera::stop_preview,
            commands::camera::capture_still,
            commands::camera::capture_burst,
            commands::camera::capture_thumbnail,
            commands::compositor::list_layouts,
            commands::compositor::list_recent_captures,
            commands::compositor::compose_strip,
            commands::compositor::list_recent_compositions,
            commands::template::get_event_template,
            commands::template::save_event_template,
            commands::template::reset_event_template,
            commands::template::import_template_image,
            commands::template::get_template_asset,
            commands::template::render_event_template_preview,
            commands::template::get_event_overlay,
            commands::template::effective_photo_count,
            commands::print::list_printers,
            commands::print::printer_status,
            commands::print::enqueue_print,
            commands::print::cancel_print,
            commands::print::retry_print,
            commands::print::list_print_jobs,
            commands::print::subscribe_print_events,
            commands::settings::get_setting,
            commands::settings::set_setting,
            commands::booth::get_booth_settings,
            commands::booth::save_booth_settings,
            commands::booth::verify_operator_pin,
            commands::booth::change_operator_pin,
            commands::booth::operator_pin_is_default,
            commands::booth::print_test_page,
            commands::events::list_events,
            commands::events::create_event,
            commands::events::update_event,
            commands::events::update_event_overrides,
            commands::events::activate_event,
            commands::events::switch_active_event,
            commands::events::close_event,
            commands::events::delete_event,
            commands::events::get_active_event,
            commands::events::get_effective_settings,
            commands::events::get_start_gate,
            commands::events::start_session,
            commands::events::finish_session,
            commands::events::get_event_stats,
            commands::events::get_global_stats,
            commands::events::export_event_csv,
            commands::design::get_api_config,
            commands::design::set_api_config,
            commands::design::test_api_connection,
            commands::design::list_remote_designs,
            commands::design::get_design_thumb,
            commands::design::cache_design,
            commands::design::get_cached_design,
            commands::design::assign_event_design,
            commands::design::prefetch_event_design,
            commands::design::refresh_event_theme,
            commands::design::generate_design,
            commands::design::cancel_generation,
            commands::design::pre_event_check,
            commands::uploads::subscribe_upload_events,
            commands::uploads::list_uploads,
            commands::uploads::get_upload_counts,
            commands::uploads::cancel_upload,
            commands::uploads::retry_upload,
            commands::uploads::retry_uploads_now,
            commands::uploads::get_share_status,
            commands::media::get_media_settings,
            commands::media::save_media_settings,
            commands::media::media_diagnostics,
            commands::media::start_media_job,
            commands::media::start_session_video,
            commands::media::finish_session_video,
            commands::media::cancel_session_video,
            commands::media::cancel_media_job,
            commands::media::get_media_job,
            commands::media::list_media_jobs,
            commands::media::subscribe_media_events,
            commands::manual::manual_list_gallery,
            commands::manual::manual_get_thumb,
            commands::manual::manual_shoot,
            commands::manual::manual_reprint,
            commands::manual::manual_bulk_reprint,
            commands::manual::manual_recompose,
            commands::manual::manual_versions,
            commands::manual::manual_alternatives,
            commands::manual::manual_retake_capture,
            commands::manual::manual_delete_soft,
            commands::manual::manual_undo_delete,
            commands::manual::manual_restore,
            commands::manual::manual_delete_hard,
            commands::manual::manual_set_favorite,
            commands::manual::manual_show_qr,
            commands::manual::manual_bulk_reupload,
            commands::manual::manual_export_selection,
            commands::manual::manual_list_actions,
            commands::media::read_media_file,
            commands::media::get_media_share,
            commands::media::release_session_video,
            commands::fleet::fleet_report_state,
            commands::fleet::get_fleet_status,
            commands::fleet::set_fleet_label,
            commands::fleet::fleet_sync_now,
            commands::trigger::start_triggers,
            commands::trigger::stop_triggers,
            commands::trigger::trigger_key,
            commands::trigger::set_trigger_diagnostics,
            commands::trigger::list_serial_ports,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // Managed state is not dropped on exit, so child processes are stopped here.
            if let tauri::RunEvent::Exit = event
                && let Some(state) = app.try_state::<AppState>()
            {
                state.media.shutdown_sessions();
            }
        });
}
