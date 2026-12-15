//! Real side effects of the remote commands.

use std::sync::Arc;

use async_trait::async_trait;

use super::commands::CommandActions;
use crate::design_api::service::DesignService;
use crate::design_api::CancelToken;
use crate::events::model::EventStatus;
use crate::events::service::EventService;
use crate::uploads::queue::UploadQueue;

pub struct AppActions {
    pub events: Arc<EventService>,
    pub design: Arc<DesignService>,
    pub uploads: Arc<UploadQueue>,
}

#[async_trait]
impl CommandActions for AppActions {
    /// Every open event with a design assigned; offline failures fall back to the cache inside the service.
    async fn prefetch_designs(&self) {
        let Ok(list) = self.events.list() else { return };
        let cancel = CancelToken::new();
        for e in list.into_iter().filter(|e| e.status != EventStatus::Closed && e.design_remote_id.is_some()) {
            if let Err(err) = self.design.prefetch_for_event(e.id, &cancel).await {
                eprintln!("fleet: design prefetch for event {} failed: {err}", e.id);
            }
        }
    }

    fn flush_uploads(&self) {
        if let Err(e) = self.uploads.retry_now() {
            eprintln!("fleet: flush uploads failed: {e}");
        }
    }
}
