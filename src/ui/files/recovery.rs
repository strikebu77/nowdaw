//! One local safety copy. A failed write must never make this revision clean
//! or suppress its retry. Saving the user's own file remains independent.
use super::*;
#[cfg(target_arch = "wasm32")]
mod browser;

pub(super) struct Recovery {
    last_attempt: Option<Instant>,
    committed: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    writing: Option<mpsc::Receiver<Result<u64>>>,
    #[cfg(target_arch = "wasm32")]
    local: browser::Local,
}

impl Recovery {
    pub fn new() -> Self {
        Self {
            last_attempt: Some(Instant::now()),
            committed: None,
            #[cfg(not(target_arch = "wasm32"))]
            path: if cfg!(test) {
                None
            } else {
                storage::data_path("Recovery.now")
            },
            #[cfg(not(target_arch = "wasm32"))]
            writing: None,
            #[cfg(target_arch = "wasm32")]
            local: browser::Local::new(),
        }
    }

    fn due(&self, revision: u64) -> bool {
        self.committed != Some(revision)
            && self
                .last_attempt
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
    }

    #[cfg(target_arch = "wasm32")]
    pub fn restoring(&self) -> bool {
        self.local.reading.is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll(&mut self) -> Option<Result<u64>> {
        let result = match self.writing.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("interrupted write")),
            Ok(result) => result,
        };
        self.writing = None;
        Some(result)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, project: &Project, revision: u64) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let project = project.clone();
        let (send, receive) = mpsc::channel();
        self.writing = Some(receive);
        self.last_attempt = Some(Instant::now());
        std::thread::spawn(move || {
            let _ = send.send(storage::save(&path, &project, true).map(|()| revision));
        });
    }
}

impl Studio {
    pub(in crate::ui) fn recovery_available(&self) -> bool {
        let recovery = &self.files.recovery;
        #[cfg(not(target_arch = "wasm32"))]
        {
            recovery.writing.is_none() && recovery.path.as_ref().is_some_and(|p| p.is_file())
        }
        #[cfg(target_arch = "wasm32")]
        {
            recovery.local.available()
        }
    }

    pub(super) fn restore_backup(&mut self) {
        let revision = self.session.revision();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.files.recovery.path.clone() {
            self.files.run("Recovering", move |_, _| {
                Ok(JobResult::Opened(storage::load(&path)?, None, revision))
            });
        }
        #[cfg(target_arch = "wasm32")]
        self.files.recovery.local.read(revision);
    }

    pub(super) fn can_replace(&self, revision: u64) -> bool {
        self.session.revision() == revision
            && !self.locked()
            && !self.session.in_gesture()
            && self.dialog.is_none()
    }

    pub(super) fn poll_recovery(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        let result = self.files.recovery.poll();
        #[cfg(target_arch = "wasm32")]
        let result = self.files.recovery.local.written();
        if let Some(result) = result {
            match result {
                Ok(revision) => self.files.recovery.committed = Some(revision),
                Err(e) => self.error(format!("Autosave failed · {e:#}")),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(result) = self.files.recovery.local.loaded() {
                match result {
                    Ok((revision, project)) if self.can_replace(revision) => {
                        self.open_project(project, true);
                        self.notify("Autosave recovered · Save a copy to keep it");
                    }
                    Ok(_) => {
                        self.error("Project changed while recovering. Your edits have been kept.")
                    }
                    Err(e) => self.error(format!("Recovery failed · {e:#}")),
                }
            }
            if !self.web_autosave || self.files.recovery.local.busy() {
                return;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.files.recovery.writing.is_some() || self.files.recovery.path.is_none() {
            return;
        }
        let revision = self.session.revision();
        if self.session.dirty()
            && self.files.recovery.due(revision)
            && !self.file_busy()
            && !self.locked()
            && !self.session.in_gesture()
            && self.dialog.is_none()
        {
            #[cfg(not(target_arch = "wasm32"))]
            self.files.recovery.start(self.session.project(), revision);
            #[cfg(target_arch = "wasm32")]
            {
                self.files.recovery.last_attempt = Some(Instant::now());
                if let Err(e) = self
                    .files
                    .recovery
                    .local
                    .write(self.session.project(), revision)
                {
                    self.error(format!("Autosave failed · {e:#}"));
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(in crate::ui) fn set_web_autosave(&mut self, enabled: bool) {
        if self.web_autosave == enabled {
            return;
        }
        self.web_autosave = enabled;
        self.files.recovery.last_attempt = None;
        self.files.recovery.committed = None;
        if !enabled {
            self.files.recovery.local.release();
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn finish_writing(studio: &mut Studio) {
        let started = Instant::now();
        while studio.files.recovery.writing.is_some() {
            assert!(started.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(1));
            studio.poll_recovery();
        }
    }

    #[test]
    fn backup_retries_after_failed_write_and_tracks_only_the_saved_revision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unavailable").join("Recovery.now");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(
            &ctx,
            Session::new(Project::default()).unwrap(),
            Files::new(None),
            None,
        );
        studio.files.recovery.path = Some(path.clone());
        studio.files.recovery.last_attempt = None;
        studio
            .session
            .edit("Rename", |p| {
                p.name = "First edit".into();
                Ok(())
            })
            .unwrap();
        let first = studio.session.revision();
        studio.poll_recovery();
        assert!(studio.files.recovery.writing.is_some());
        assert!(!studio.files.busy(), "autosave must not block Save");
        finish_writing(&mut studio);
        assert!(studio.files.recovery.committed.is_none());
        assert!(studio.notice.as_ref().unwrap().error);
        assert!(!studio.files.recovery.due(first), "throttle retries");

        std::fs::create_dir(path.parent().unwrap()).unwrap();
        studio.files.recovery.last_attempt = None;
        studio.poll_recovery();
        studio
            .session
            .edit("Another edit", |p| {
                p.name = "Second edit".into();
                Ok(())
            })
            .unwrap();
        finish_writing(&mut studio);
        assert!(studio.recovery_available());
        assert_eq!(storage::load(&path).unwrap().name, "First edit");
        assert_eq!(studio.files.recovery.committed, Some(first));
        assert!(studio.session.dirty());
        studio.files.recovery.last_attempt = None;
        studio.poll_recovery();
        finish_writing(&mut studio);
        assert_eq!(storage::load(&path).unwrap().name, "Second edit");
        studio.files.recovery.last_attempt = None;
        studio.poll_recovery();
        assert!(
            studio.files.recovery.writing.is_none(),
            "unchanged revision"
        );
    }

    #[test]
    fn restore_never_overwrites_a_new_edit_and_opens_as_an_unsaved_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Recovery.now");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(
            &ctx,
            Session::new(Project::default()).unwrap(),
            Files::new(None),
            None,
        );
        let mut copy = Project::default();
        copy.name = "Recovered".into();
        storage::save(&path, &copy, false).unwrap();
        studio.files.recovery.path = Some(path);
        let finish = |studio: &mut Studio| {
            let started = Instant::now();
            while studio.files.busy() {
                assert!(started.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(1));
                let _ = ctx.run(Default::default(), |ctx| studio.poll_files(ctx));
            }
        };
        studio.restore_backup();
        studio
            .session
            .edit("New work", |p| {
                p.name = "New work".into();
                Ok(())
            })
            .unwrap();
        finish(&mut studio);
        assert_eq!(studio.p().name, "New work");
        assert!(studio.notice.as_ref().unwrap().error);
        studio.restore_backup();
        finish(&mut studio);
        assert_eq!(studio.p().name, "Recovered");
        assert!(studio.session.dirty());
        assert!(studio.files.path.is_none());
    }
}
