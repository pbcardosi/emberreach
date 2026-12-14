//! Saving off the game loop.
//!
//! A database write takes milliseconds, and with a hundred players an
//! autosave would stall a tick for far longer than players notice. The
//! [`Saver`] owns its own database connection on a thread and writes
//! characters in the order they were queued. Each queued batch (a trade's
//! two sides, say) is still one transaction.
//!
//! Loads stay on the game loop, but go through [`Saver::flush`] first, so a
//! player who logs out and straight back in never loads a stale save.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use emberreach_shared::login::AccountId;

use crate::store::{CharacterSave, Store};

enum Job {
    Save(Vec<CharacterSave>),
    /// Answered once every job queued before it is done.
    Barrier(Sender<()>),
}

pub struct Saver {
    jobs: Option<Sender<Job>>,
    failed: Receiver<AccountId>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn start(mut store: Box<dyn Store>) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let (report, failed) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("saver".into())
            .spawn(move || {
                for job in queue {
                    match job {
                        Job::Save(saves) => {
                            let refs: Vec<&CharacterSave> = saves.iter().collect();
                            if let Err(e) = store.save_characters(&refs) {
                                log::error!("saving {} character(s): {e}", saves.len());
                                for s in &saves {
                                    let _ = report.send(s.account);
                                }
                            }
                        }
                        Job::Barrier(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .expect("spawn saver thread");
        Self {
            jobs: Some(jobs),
            failed,
            thread: Some(thread),
        }
    }

    /// Queues characters to be saved together, in one transaction.
    pub fn save(&self, saves: Vec<CharacterSave>) {
        if saves.is_empty() {
            return;
        }
        if let Some(jobs) = &self.jobs
            && jobs.send(Job::Save(saves)).is_err()
        {
            log::error!("the saver thread has stopped; progress isn't being saved");
        }
    }

    /// Waits until everything queued so far is written (or has failed).
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if let Some(jobs) = &self.jobs
            && jobs.send(Job::Barrier(done)).is_ok()
        {
            let _ = wait.recv();
        }
    }

    /// Accounts whose saves failed since the last call, to be tried again.
    pub fn failures(&self) -> Vec<AccountId> {
        self.failed.try_iter().collect()
    }
}

impl Drop for Saver {
    /// Writes everything still queued before the server goes away.
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SqliteStore;
    use emberreach_shared::map::TilePos;

    fn blank(account: AccountId) -> CharacterSave {
        CharacterSave {
            account,
            pos: TilePos::new(3, 4),
            skills: Default::default(),
            inventory: Default::default(),
            vault: Default::default(),
            equipment: Default::default(),
            quests: Default::default(),
        }
    }

    #[test]
    fn saves_in_order_and_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut reader = SqliteStore::open(&path).unwrap();
        let id = reader.create_account("Ash", "x").unwrap();
        let saver = Saver::start(Box::new(SqliteStore::open(&path).unwrap()));
        for x in 0..20 {
            let mut s = blank(id);
            s.pos = TilePos::new(x, 1);
            saver.save(vec![s]);
        }
        saver.flush();
        assert_eq!(
            reader.load_character(id).unwrap().unwrap().pos,
            TilePos::new(19, 1)
        );
        assert!(saver.failures().is_empty());
    }

    #[test]
    fn failures_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let saver = Saver::start(Box::new(SqliteStore::open(&dir.path().join("db")).unwrap()));
        // No such account: the foreign key refuses it.
        saver.save(vec![blank(99)]);
        saver.flush();
        assert_eq!(saver.failures(), vec![99]);
    }

    #[test]
    fn dropping_writes_what_is_queued() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut reader = SqliteStore::open(&path).unwrap();
        let id = reader.create_account("Ash", "x").unwrap();
        let saver = Saver::start(Box::new(SqliteStore::open(&path).unwrap()));
        saver.save(vec![blank(id)]);
        drop(saver);
        assert!(reader.load_character(id).unwrap().is_some());
    }
}
