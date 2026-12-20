use humhum_state::ProjectStore;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use uuid::Uuid;

pub(crate) type OnSavedCallback = Arc<dyn Fn(&Path, Uuid) + Send + Sync>;

pub(crate) struct SaveJob {
    pub project_session: Uuid,
    pub destination: PathBuf,
    pub store: ProjectStore,
    pub on_saved: Option<OnSavedCallback>,
}

#[derive(Default)]
struct QueueState {
    pending: VecDeque<SaveJob>,
    in_flight: bool,
    shutting_down: bool,
    last_error: Option<String>,
    completed_writes: u64,
}

/// Single-writer asynchronous persistence queue with same-target coalescing.
///
/// Memory edits never block on disk I/O. In-place saves enqueue the latest immutable
/// `ProjectStore` snapshot (and its shared `BlobStore`), coalesce redundant pending
/// writes for the same `(project_session, destination)`, and drain cleanly on `flush`
/// or daemon shutdown.
pub(crate) struct PersistenceQueue {
    inner: Arc<(Mutex<QueueState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for PersistenceQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl PersistenceQueue {
    #[must_use]
    pub(crate) fn new() -> Self {
        let inner = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));
        let thread_inner = Arc::clone(&inner);
        let handle = std::thread::Builder::new()
            .name("humhum-persistence-writer".into())
            .spawn(move || writer_loop(thread_inner))
            .expect("spawn persistence writer thread");
        Self {
            inner,
            worker: Mutex::new(Some(handle)),
        }
    }

    pub(crate) fn enqueue(&self, job: SaveJob) -> Result<(), String> {
        let (lock, cv) = &*self.inner;
        let mut state = lock
            .lock()
            .map_err(|_| "persistence queue lock poisoned".to_owned())?;
        if state.shutting_down {
            return Err("persistence queue is shutting down".to_owned());
        }
        if let Some(tail) = state.pending.back_mut()
            && tail.project_session == job.project_session
            && tail.destination == job.destination
        {
            *tail = job;
        } else {
            state.pending.push_back(job);
        }
        cv.notify_all();
        Ok(())
    }

    pub(crate) fn flush_blocking(&self) -> Result<(), String> {
        let (lock, cv) = &*self.inner;
        let state = lock
            .lock()
            .map_err(|_| "persistence queue lock poisoned".to_owned())?;
        let state = cv
            .wait_while(state, |s| !s.pending.is_empty() || s.in_flight)
            .map_err(|_| "persistence queue lock poisoned".to_owned())?;
        if let Some(err) = state.last_error.clone() {
            return Err(err);
        }
        Ok(())
    }

    pub(crate) async fn flush(&self) -> Result<(), String> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let (lock, cv) = &*inner;
            let state = lock
                .lock()
                .map_err(|_| "persistence queue lock poisoned".to_owned())?;
            let state = cv
                .wait_while(state, |s| !s.pending.is_empty() || s.in_flight)
                .map_err(|_| "persistence queue lock poisoned".to_owned())?;
            if let Some(err) = state.last_error.clone() {
                return Err(err);
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("persistence flush task panicked: {e}"))?
    }

    pub(crate) fn shutdown_blocking(&self) -> Result<(), String> {
        let flush_res = {
            let (lock, cv) = &*self.inner;
            let mut state = lock
                .lock()
                .map_err(|_| "persistence queue lock poisoned".to_owned())?;
            state.shutting_down = true;
            cv.notify_all();
            drop(state);
            self.flush_blocking()
        };
        if let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
        flush_res
    }

    #[cfg(test)]
    pub(crate) fn completed_writes(&self) -> u64 {
        let (lock, _) = &*self.inner;
        lock.lock().map_or(0, |s| s.completed_writes)
    }
}

impl Drop for PersistenceQueue {
    fn drop(&mut self) {
        let _ = self.shutdown_blocking();
    }
}

fn writer_loop(inner: Arc<(Mutex<QueueState>, Condvar)>) {
    let (lock, cv) = &*inner;
    loop {
        let job = {
            let Ok(state) = lock.lock() else {
                return;
            };
            let Ok(mut state) = cv.wait_while(state, |s| s.pending.is_empty() && !s.shutting_down)
            else {
                return;
            };
            if state.pending.is_empty() && state.shutting_down {
                return;
            }
            let Some(job) = state.pending.pop_front() else {
                continue;
            };
            state.in_flight = true;
            job
        };

        let result = job.store.save_to_dir(&job.destination);
        if result.is_ok()
            && let Some(on_saved) = &job.on_saved
        {
            on_saved(&job.destination, job.project_session);
        }

        if let Ok(mut state) = lock.lock() {
            state.in_flight = false;
            match result {
                Ok(()) => {
                    state.last_error = None;
                    state.completed_writes = state.completed_writes.saturating_add(1);
                }
                Err(err) => {
                    tracing::error!(
                        error = %err,
                        path = %job.destination.display(),
                        "async project persistence failed"
                    );
                    state.last_error = Some(err.to_string());
                }
            }
            cv.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{Command, ProjectState};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn coalesces_pending_saves_and_flushes_latest_state() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("coalesce");
        let mut store = ProjectStore::new(ProjectState::new("Initial"));
        store.save_to_dir(&pkg).unwrap();

        let queue = PersistenceQueue::new();
        let session = Uuid::new_v4();
        let gate_hits = Arc::new(AtomicUsize::new(0));
        let blocker = Arc::new((Mutex::new(true), Condvar::new()));

        // First job blocks in on_saved so subsequent enqueues coalesce in the pending queue.
        let blocker_clone = Arc::clone(&blocker);
        let hits_clone = Arc::clone(&gate_hits);
        store
            .apply_command(Command::SetProjectMeta {
                name: "Step 1".into(),
            })
            .unwrap();
        queue
            .enqueue(SaveJob {
                project_session: session,
                destination: pkg.clone(),
                store: store.clone(),
                on_saved: Some(Arc::new(move |_, _| {
                    hits_clone.fetch_add(1, Ordering::SeqCst);
                    let (lock, cv) = &*blocker_clone;
                    let guard = lock.lock().unwrap();
                    let _guard = cv.wait_while(guard, |blocked| *blocked).unwrap();
                })),
            })
            .unwrap();

        // Wait until job 1 is actively running in_flight.
        let start = std::time::Instant::now();
        while gate_hits.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(5));
        }

        // Enqueue steps 2, 3, 4 while job 1 is in flight; they must coalesce into 1 write.
        for idx in 2..=4 {
            store
                .apply_command(Command::SetProjectMeta {
                    name: format!("Step {idx}"),
                })
                .unwrap();
            queue
                .enqueue(SaveJob {
                    project_session: session,
                    destination: pkg.clone(),
                    store: store.clone(),
                    on_saved: None,
                })
                .unwrap();
        }

        // Release job 1 and flush.
        {
            let (lock, cv) = &*blocker;
            *lock.lock().unwrap() = false;
            cv.notify_all();
        }
        queue.flush_blocking().unwrap();

        assert_eq!(queue.completed_writes(), 2);
        let reloaded = ProjectStore::load_from_dir(&pkg).unwrap();
        assert_eq!(reloaded.current_state().name, "Step 4");
    }

    #[test]
    fn flush_surfaces_async_write_failure_explicitly() {
        let dir = tempfile::tempdir().unwrap();
        let file_instead_of_dir = dir.path().join("not-a-dir");
        std::fs::write(&file_instead_of_dir, b"occupied").unwrap();

        let queue = PersistenceQueue::new();
        queue
            .enqueue(SaveJob {
                project_session: Uuid::new_v4(),
                destination: file_instead_of_dir,
                store: ProjectStore::new(ProjectState::new("Fail")),
                on_saved: None,
            })
            .unwrap();

        let err = queue
            .flush_blocking()
            .expect_err("async write to regular file must report failure");
        assert!(
            !err.is_empty() && queue.completed_writes() == 0,
            "unexpected error: {err}"
        );
        // UI observers cannot consume a failure before the close barrier sees it.
        assert_eq!(queue.flush_blocking().unwrap_err(), err);
        queue
            .enqueue(SaveJob {
                project_session: Uuid::new_v4(),
                destination: dir.path().join("retry"),
                store: ProjectStore::new(ProjectState::new("Retry")),
                on_saved: None,
            })
            .unwrap();
        queue.flush_blocking().unwrap();
        assert_eq!(queue.completed_writes(), 1);
    }
}
