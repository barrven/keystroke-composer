//! Copies of unsaved work, to get it back after a crash.
//!
//! Every running copy of the app has a file of its own in the recovery folder, `<id>.json`, and
//! holds a lock on `<id>.lock` for as long as it runs. A copy whose lock is free was left behind.
//! The score's own file is never touched.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::document::write_replacing;
use crate::model::Score;

const FORMAT_VERSION: u32 = 1;

/// Unsaved work, with what is needed to go on as if the app had never closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnsavedWork {
    pub score: Score,
    pub file_path: Option<String>,
    pub unsupported: Vec<String>,
}

#[derive(Serialize)]
struct CopyOut<'a> {
    format_version: u32,
    saved_at: u64,
    work: &'a UnsavedWork,
}

#[derive(Deserialize)]
struct CopyIn {
    format_version: u32,
    saved_at: u64,
    work: UnsavedWork,
}

/// What the user is asked about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundCopy {
    pub id: String,
    pub title: String,
    pub file_path: Option<String>,
    /// Seconds since 1970.
    pub saved_at: u64,
}

/// A copy's name, which is this app's for as long as the lock is held.
struct Slot {
    id: String,
    _lock: File,
}

struct Abandoned {
    slot: Slot,
    saved_at: u64,
    work: UnsavedWork,
}

pub struct Recovery {
    dir: PathBuf,
    own: Slot,
    /// What the own copy has in it.
    written: Option<UnsavedWork>,
    /// Left behind by others, newest first.
    abandoned: Vec<Abandoned>,
    /// The user is done with this window, so nothing more is copied.
    closed: bool,
}

impl Recovery {
    pub fn start(dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&dir).map_err(describe)?;
        let mut abandoned: Vec<Abandoned> = fs::read_dir(&dir)
            .map_err(describe)?
            .flatten()
            .filter_map(|entry| read_abandoned(&dir, &entry.path()))
            .collect();
        remove_old_locks(&dir);
        abandoned.sort_by_key(|copy| std::cmp::Reverse(copy.saved_at));
        let millis = since_1970().as_millis();
        let id = format!("{}-{millis}", std::process::id());
        let own = lock(&dir, id).ok_or("Could not lock the recovery copy")?;
        Ok(Self { dir, own, written: None, abandoned, closed: false })
    }

    /// The newest copy that was left behind.
    pub fn found(&self) -> Option<FoundCopy> {
        self.abandoned.first().map(|copy| FoundCopy {
            id: copy.slot.id.clone(),
            title: copy.work.score.metadata.title.clone(),
            file_path: copy.work.file_path.clone(),
            saved_at: copy.saved_at,
        })
    }

    /// Takes over a copy that was left behind. It stays on disk until the work is saved.
    pub fn recover(&mut self, id: &str) -> Option<UnsavedWork> {
        let index = self.abandoned.iter().position(|copy| copy.slot.id == id)?;
        let copy = self.abandoned.remove(index);
        let _ = self.clear();
        let old = std::mem::replace(&mut self.own, copy.slot);
        self.remove_lock(old);
        self.written = Some(copy.work.clone());
        Some(copy.work)
    }

    /// Deletes a copy that was left behind.
    pub fn discard(&mut self, id: &str) -> Result<(), String> {
        if let Some(index) = self.abandoned.iter().position(|copy| copy.slot.id == id) {
            remove(&self.copy_path(id))?;
            let copy = self.abandoned.remove(index);
            self.remove_lock(copy.slot);
        }
        Ok(())
    }

    /// Whether `score` is not in the copy yet.
    pub fn is_behind(&self, score: &Score) -> bool {
        !self.closed && self.written.as_ref().is_none_or(|work| work.score != *score)
    }

    pub fn write(&mut self, work: UnsavedWork) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let copy = CopyOut {
            format_version: FORMAT_VERSION,
            saved_at: since_1970().as_secs(),
            work: &work,
        };
        let bytes = serde_json::to_vec(&copy).map_err(|e| e.to_string())?;
        write_replacing(&self.copy_path(&self.own.id), &bytes).map_err(describe)?;
        self.written = Some(work);
        Ok(())
    }

    /// Removes the own copy: the work in it was saved or given up.
    pub fn clear(&mut self) -> Result<(), String> {
        self.written = None;
        remove(&self.copy_path(&self.own.id))
    }

    /// Like `clear`, and copies nothing from now on.
    pub fn close(&mut self) -> Result<(), String> {
        self.closed = true;
        let _ = fs::remove_file(lock_path(&self.dir, &self.own.id));
        self.clear()
    }

    fn copy_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn remove_lock(&self, slot: Slot) {
        let path = lock_path(&self.dir, &slot.id);
        drop(slot);
        let _ = fs::remove_file(path);
    }
}

fn read_abandoned(dir: &Path, path: &Path) -> Option<Abandoned> {
    if path.extension()? != "json" {
        return None;
    }
    let slot = lock(dir, path.file_stem()?.to_str()?.to_string())?;
    // One that can't be read stays where it is; a newer version of the app may have written it.
    let copy: CopyIn = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let usable = copy.format_version <= FORMAT_VERSION && !copy.work.score.staves.is_empty();
    usable.then_some(Abandoned { slot, saved_at: copy.saved_at, work: copy.work })
}

/// Locks without a copy, from runs that had no unsaved work when they ended. New ones are left
/// alone, as an app that is starting right now may not hold its lock yet.
fn remove_old_locks(dir: &Path) {
    for path in fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
        let is_lock = path.extension().is_some_and(|e| e == "lock");
        if !is_lock || path.with_extension("json").exists() {
            continue;
        }
        let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let old = age.is_some_and(|age| age.as_secs() > 60);
        if old && File::open(&path).is_ok_and(|file| file.try_lock().is_ok()) {
            let _ = fs::remove_file(&path);
        }
    }
}

fn lock_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

/// The system frees the lock when the app ends, however it ends.
fn lock(dir: &Path, id: String) -> Option<Slot> {
    let file = File::create(lock_path(dir, &id)).ok()?;
    file.try_lock().ok()?;
    Some(Slot { id, _lock: file })
}

fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(describe(e)),
        _ => Ok(()),
    }
}

fn describe(e: std::io::Error) -> String {
    format!("Could not keep a recovery copy: {e}")
}

fn since_1970() -> std::time::Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kc-recovery-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn work(title: &str) -> UnsavedWork {
        let mut score = Score::new_starter();
        score.metadata.title = title.to_string();
        UnsavedWork {
            score,
            file_path: Some("tune.musicxml".to_string()),
            unsupported: vec!["pedal marks (2)".to_string()],
        }
    }

    /// Starts another copy of the app; ids are made from the time.
    fn start(dir: &Path) -> Recovery {
        std::thread::sleep(std::time::Duration::from_millis(3));
        Recovery::start(dir.to_path_buf()).unwrap()
    }

    #[test]
    fn work_left_by_a_crash_is_found_and_kept_until_saved() {
        let dir = temp_dir("crash");
        let mut first = start(&dir);
        first.write(work("Lost")).unwrap();
        assert!(!first.is_behind(&work("Lost").score));
        assert!(first.is_behind(&work("Changed").score));
        drop(first); // ends without cleaning up

        let mut second = start(&dir);
        let found = second.found().unwrap();
        assert_eq!(found.title, "Lost");
        assert_eq!(second.recover(&found.id), Some(work("Lost")));
        assert_eq!(second.found(), None);
        drop(second); // crashes again before anything was written

        let mut third = start(&dir);
        let id = third.found().unwrap().id;
        third.recover(&id).unwrap();
        third.clear().unwrap(); // saved
        drop(third);
        assert_eq!(start(&dir).found(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn work_of_a_running_app_is_left_alone() {
        let dir = temp_dir("running");
        let mut running = start(&dir);
        running.write(work("Open elsewhere")).unwrap();
        assert_eq!(start(&dir).found(), None);
        drop(running);
        assert!(start(&dir).found().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_and_discarding_leave_nothing_behind() {
        let dir = temp_dir("close");
        let mut app = start(&dir);
        app.write(work("Unwanted")).unwrap();
        app.close().unwrap();
        app.write(work("Too late")).unwrap();
        drop(app);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        for title in ["Older", "Newer"] {
            start(&dir).write(work(title)).unwrap();
        }
        let mut app = start(&dir);
        while let Some(found) = app.found() {
            app.discard(&found.id).unwrap();
        }
        app.close().unwrap();
        drop(app);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_copies_are_passed_over_and_kept() {
        let dir = temp_dir("damaged");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("1-1.json"), "{").unwrap();
        assert_eq!(start(&dir).found(), None);
        assert!(dir.join("1-1.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
