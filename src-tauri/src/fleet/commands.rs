//! Remote commands from the heartbeat response. Only the fixed set below can run; every command id is executed at
//! most once (the server redelivers until it sees the ack) and acked on the next heartbeat.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;

use super::store::Store;
use super::RemoteCommand;
use crate::db::Db;

pub const KEY_GUEST_LOCKED: &str = "fleet.guest_locked";

/// Blocks new guest sessions while the operator (or the panel) wants the booth parked. Survives restarts.
#[derive(Clone)]
pub struct GuestLock {
    flag: Arc<AtomicBool>,
    db: Db,
}

impl GuestLock {
    pub fn load(db: Db) -> Self {
        let locked = db.get_setting::<bool>(KEY_GUEST_LOCKED).ok().flatten().unwrap_or(false);
        Self { flag: Arc::new(AtomicBool::new(locked)), db }
    }

    pub fn is_locked(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn set(&self, locked: bool) {
        self.flag.store(locked, Ordering::SeqCst);
        let _ = self.db.set_setting(KEY_GUEST_LOCKED, &locked);
    }
}

/// Side effects of the commands, behind a trait so the executor is testable without the rest of the app.
#[async_trait]
pub trait CommandActions: Send + Sync {
    /// Downloads the design of every event that still needs one.
    async fn prefetch_designs(&self);
    /// Clears the upload backoff so queued uploads go out now.
    fn flush_uploads(&self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandResult {
    Done(String),
    Duplicate(String),
    Unsupported(String),
}

/// Runs the not-yet-handled commands in order and records each one for the next ack.
pub async fn execute(store: &Store, lock: &GuestLock, actions: &dyn CommandActions, commands: &[RemoteCommand]) -> Vec<CommandResult> {
    let mut out = Vec::new();
    for c in commands {
        if store.command_handled(&c.id) {
            out.push(CommandResult::Duplicate(c.id.clone()));
            continue;
        }
        let supported = match c.kind.as_str() {
            // Forget the applied version so the server sends the current config again.
            "refresh_config" => { let _ = store.set_config_version(0); true },
            "prefetch_designs" => {
                actions.prefetch_designs().await;
                true
            }
            "flush_uploads" => {
                actions.flush_uploads();
                true
            }
            "lock_guest_flow" => {
                lock.set(true);
                true
            }
            "unlock_guest_flow" => {
                lock.set(false);
                true
            }
            _ => false,
        };
        // Unsupported commands are acked too, otherwise the server would redeliver them forever.
        let _ = store.record_command(&c.id);
        out.push(if supported { CommandResult::Done(c.id.clone()) } else { CommandResult::Unsupported(c.id.clone()) });
    }
    out
}

#[cfg(test)]
pub mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;
    use crate::fleet::store::tests::store;

    #[derive(Default)]
    pub struct Recorder {
        pub prefetches: AtomicU32,
        pub flushes: AtomicU32,
    }

    #[async_trait]
    impl CommandActions for Recorder {
        async fn prefetch_designs(&self) {
            self.prefetches.fetch_add(1, Ordering::SeqCst);
        }
        fn flush_uploads(&self) {
            self.flushes.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn cmd(id: &str, kind: &str) -> RemoteCommand {
        RemoteCommand { id: id.into(), kind: kind.into() }
    }

    #[tokio::test]
    async fn runs_each_supported_command_once_and_queues_the_acks() {
        let (st, _) = store();
        let lock = GuestLock::load(Db::open_in_memory().unwrap());
        let rec = Recorder::default();
        st.set_config_version(9).unwrap();
        let cmds = [cmd("1", "prefetch_designs"), cmd("2", "flush_uploads"), cmd("3", "refresh_config"), cmd("4", "lock_guest_flow")];
        let r = execute(&st, &lock, &rec, &cmds).await;
        assert!(r.iter().all(|x| matches!(x, CommandResult::Done(_))));
        assert_eq!((rec.prefetches.load(Ordering::SeqCst), rec.flushes.load(Ordering::SeqCst)), (1, 1));
        assert_eq!(st.config_version(), 0);
        assert!(lock.is_locked());
        assert_eq!(st.pending_acks(), ["1", "2", "3", "4"]);
        // Redelivery before the ack arrives does nothing.
        let r = execute(&st, &lock, &rec, &[cmd("1", "prefetch_designs"), cmd("5", "unlock_guest_flow")]).await;
        assert_eq!(r, [CommandResult::Duplicate("1".into()), CommandResult::Done("5".into())]);
        assert_eq!(rec.prefetches.load(Ordering::SeqCst), 1);
        assert!(!lock.is_locked());
    }

    #[tokio::test]
    async fn unknown_commands_are_acked_but_never_executed() {
        let (st, _) = store();
        let lock = GuestLock::load(Db::open_in_memory().unwrap());
        let rec = Recorder::default();
        let r = execute(&st, &lock, &rec, &[cmd("x", "format_disk")]).await;
        assert_eq!(r, [CommandResult::Unsupported("x".into())]);
        assert_eq!(st.pending_acks(), ["x"]);
        assert_eq!((rec.prefetches.load(Ordering::SeqCst), rec.flushes.load(Ordering::SeqCst)), (0, 0));
        assert!(!lock.is_locked());
    }

    #[test]
    fn guest_lock_survives_a_restart() {
        let db = Db::open_in_memory().unwrap();
        let l = GuestLock::load(db.clone());
        assert!(!l.is_locked());
        l.set(true);
        assert!(GuestLock::load(db).is_locked());
    }
}
