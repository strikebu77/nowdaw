mod recovery;
use super::*;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage;
use anyhow::ensure;
use dialogs::Next;
use recovery::Recovery;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportMode {
    Mix,
    Loop,
    Track,
    Stems,
    Groups,
    Midi,
}
impl ExportMode {
    pub fn can_analyze(self) -> bool {
        matches!(self, Self::Mix | Self::Loop | Self::Track)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mix => "Full mix",
            Self::Loop => "Loop range",
            Self::Track => "Selected track",
            Self::Stems => "All tracks as stems",
            Self::Groups => "Stems by bus",
            Self::Midi => "MIDI file",
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Measurement {
    revision: u64,
    track: Option<Id>,
    mode: ExportMode,
    rate: u32,
    tail: f64,
}
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
enum Offline {
    Analyze(Measurement),
    Write,
}
#[derive(Clone, Copy)]
enum Process {
    Bounce,
    Stretch,
    Consolidate,
}
impl Process {
    fn label(self) -> &'static str {
        match self {
            Self::Bounce => "Bounce in place",
            Self::Stretch => "Time & pitch",
            Self::Consolidate => "Consolidate clips",
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn progress(self) -> &'static str {
        match self {
            Self::Bounce => "Bouncing track",
            Self::Stretch => "Stretching audio",
            Self::Consolidate => "Joining clips",
        }
    }
    fn message(self) -> &'static str {
        match self {
            Self::Bounce => "Bounced to audio · Original track muted",
            Self::Stretch => "Time & pitch applied · Original kept in Project Media",
            Self::Consolidate => "Joined selected clips · One region per track",
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
enum JobResult {
    Analyzed(Measurement, dsp::Analysis),
    Exported(String),
    Saved(PathBuf, Checkpoint, Option<Next>),
    Opened(Project, Option<PathBuf>, u64),
    Imported(Project, u64, Vec<Id>),
    Processed(Project, u64, Vec<Id>, Process),
}
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    result: mpsc::Receiver<Result<JobResult>>,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    name: &'static str,
}

pub(crate) struct Files {
    #[cfg(target_arch = "wasm32")]
    offline: Option<Offline>,
    #[cfg(not(target_arch = "wasm32"))]
    pub path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
    recovery: Recovery,
    pub(super) mode: ExportMode,
    pub(super) sampler: Option<SampleTarget>,
    pub drop_pending: Option<(String, Vec<u8>)>,
}
impl Files {
    pub fn new(#[cfg(not(target_arch = "wasm32"))] path: Option<PathBuf>) -> Self {
        Self {
            #[cfg(target_arch = "wasm32")]
            offline: None,
            #[cfg(not(target_arch = "wasm32"))]
            path,
            #[cfg(not(target_arch = "wasm32"))]
            job: None,
            recovery: Recovery::new(),
            mode: ExportMode::Mix,
            sampler: None,
            drop_pending: None,
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn run(
        &mut self,
        label: &'static str,
        op: impl FnOnce(Arc<AtomicBool>, Arc<AtomicU32>) -> Result<JobResult> + Send + 'static,
    ) {
        let (send, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        self.job = Some(Job {
            result,
            cancel: cancel.clone(),
            progress: progress.clone(),
            name: label,
        });
        std::thread::spawn(move || {
            let _ = send.send(op(cancel, progress));
        });
    }
    pub fn busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.job.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.offline.is_some() || self.recovery.restoring()
        }
    }
}
fn safe_name(s: &str) -> String {
    let clean: String = s
        .chars()
        .take(80)
        .map(|c| {
            if c.is_alphanumeric() || " _-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.trim().is_empty() {
        "Project".into()
    } else {
        clean
    }
}
pub(super) struct SampleTarget {
    pub track: Id,
    pub key: Option<u8>,
    pub revision: u64,
    pub instrument: Instrument,
}
fn import(
    p: &mut Project,
    inputs: Vec<(String, Vec<u8>)>,
    at: f64,
    selected: Option<Id>,
    sampler: Option<SampleTarget>,
) -> Result<Vec<Id>> {
    let mut clips = vec![];
    if let Some(target) = sampler {
        let (name, bytes) = inputs.into_iter().next().context("missing sample")?;
        let asset = p.add_sample(decode_audio(&name, bytes)?);
        p.track_mut(target.track)?.instrument = target.instrument;
        p.map_sample(target.track, target.key, Some(asset), None)?;
    } else {
        for (i, (name, bytes)) in inputs.into_iter().enumerate() {
            clips.extend(import_file(
                p,
                &name,
                bytes,
                at,
                if i == 0 { selected } else { None },
            )?);
        }
    }
    p.validate()?;
    Ok(clips)
}
impl Studio {
    fn file_ready(&mut self) -> bool {
        if self.locked() {
            self.notify("Stop recording first");
            return false;
        }
        if self.file_busy() {
            self.notify("Finish the current file operation first");
            return false;
        }
        true
    }
    pub(super) fn ask_open(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.request(Next::Open);
        // Ask to replace the current project when the browser returns file
        // data, so a cancelled chooser never asks to discard the session.
        #[cfg(target_arch = "wasm32")]
        if self.file_ready() {
            self.proceed(Next::Open);
        }
    }
    pub(super) fn ask_new(&mut self, demo: bool) {
        self.request(Next::New(demo));
    }
    pub(super) fn recover(&mut self) {
        self.request(Next::Recover);
    }
    pub(super) fn request(&mut self, next: Next) {
        if !self.file_ready() {
            return;
        }
        if self.session.dirty() {
            self.dialog = Some(Dialog::Confirm(next));
        } else {
            self.proceed(next);
        }
    }
    pub(super) fn proceed(&mut self, next: Next) {
        match next {
            Next::New(demo) => {
                self.open_project(if demo { starter() } else { Project::default() }, false)
            }
            Next::Open => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("NowDAW project", &["now"])
                    .pick_file()
                {
                    let revision = self.session.revision();
                    self.files.run("Opening", move |_, _| {
                        Ok(JobResult::Opened(
                            storage::load(&path)?,
                            Some(path),
                            revision,
                        ))
                    });
                }
                #[cfg(target_arch = "wasm32")]
                web::pickFile(".now");
            }
            Next::Recover => self.restore_backup(),
            #[cfg(not(target_arch = "wasm32"))]
            Next::RecoverTake => {
                if let Some(path) = self.journal.available().map(|p| p.to_owned()) {
                    let revision = self.session.revision();
                    self.files.run("Recovering recording", move |_, _| {
                        Ok(JobResult::Opened(
                            crate::audio::journal::recover(&path)?,
                            None,
                            revision,
                        ))
                    });
                }
            }
            Next::Dropped => {
                if let Some((_, bytes)) = self.files.drop_pending.take()
                    && let Some(p) = self.check(read_project(&bytes[..]))
                {
                    self.open_project(p, false);
                }
            }
            Next::Quit => {
                self.allow_quit = true;
            }
        }
    }
    fn open_project(&mut self, project: Project, recovered: bool) {
        self.stop(true);
        self.flags.monitor = false;
        self.flags.cycle = false;
        let _ = self.audio.set_input(false);
        let result = self.session.replace(project);
        if self.check(result).is_none() {
            return;
        }
        if recovered {
            self.session.mark_unsaved();
        }
        self.view = View::new(self.session.project());
        self.clipboard = None;
        self.punch = Punch::Off;
        self.replace = true;
        self.reload = true;
        self.files.sampler = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.files.path = None;
            self.rack.clear();
            self.rack.library = Default::default();
        }
    }
    pub(super) fn save(&mut self, save_as: bool) {
        self.save_then(save_as, None);
    }
    pub(super) fn save_then(&mut self, save_as: bool, next: Option<Next>) {
        if !self.file_ready() {
            return;
        }
        let name = format!("{}.now", safe_name(&self.p().name));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = if !save_as && self.files.path.is_some() {
                self.files.path.clone()
            } else {
                rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("NowDAW project", &["now"])
                    .save_file()
            };
            let Some(path) = path else {
                return;
            };
            let project = self.p().clone();
            let checkpoint = self.session.checkpoint();
            self.files.run("Saving", move |_, _| {
                storage::save(&path, &project, true)?;
                Ok(JobResult::Saved(path, checkpoint, next))
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = save_as;
            let mut out = vec![];
            let result = write_project(self.p(), &mut out);
            if self.check(result).is_some() {
                web::download(&name, &out);
                self.session.mark_saved();
                self.notify("Project download ready");
                if let Some(next) = next {
                    self.proceed(next);
                }
            }
        }
    }
    pub(super) fn import_sample(&mut self, track: Id, key: Option<u8>, instrument: Instrument) {
        if self.file_ready() {
            self.files.sampler = Some(SampleTarget {
                track,
                key,
                instrument,
                revision: self.session.revision(),
            });
            self.import_dialog();
        }
    }
    pub(super) fn import_dialog(&mut self) {
        if !self.file_ready() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dialog = rfd::FileDialog::new().add_filter("Audio", AUDIO_EXTS);
            if self.files.sampler.is_some() {
                if let Some(path) = dialog.pick_file() {
                    self.import_paths(vec![path]);
                } else {
                    self.files.sampler = None;
                }
            } else if let Some(paths) = dialog.add_filter("MIDI", MIDI_EXTS).pick_files() {
                self.import_paths(paths);
            }
        }
        #[cfg(target_arch = "wasm32")]
        web::pickFile(if self.files.sampler.is_some() {
            ".wav,.flac,.ogg,.mp3,.aif,.aiff,.m4a,.aac"
        } else {
            ".wav,.flac,.ogg,.mp3,.aif,.aiff,.m4a,.aac,.mid,.midi"
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn import_paths(&mut self, paths: Vec<PathBuf>) {
        let mut p = self.p().clone();
        let revision = self.session.revision();
        let at = self.snap_song(self.beat()).max(0.);
        let track = (self.view.track != 0).then_some(self.view.track);
        let sampler = self.files.sampler.take();
        self.files.run("Importing", move |_, _| {
            ensure!(
                sampler.as_ref().is_none_or(|s| s.revision == revision),
                "project changed before sample import"
            );
            let mut inputs = vec![];
            for path in paths {
                let name = path
                    .file_name()
                    .context("missing file name")?
                    .to_string_lossy()
                    .to_string();
                inputs.push((name, storage::read_media(&path)?));
            }
            let ids = import(&mut p, inputs, at, track, sampler)?;
            Ok(JobResult::Imported(p, revision, ids))
        });
    }
    fn accept_data(&mut self, name: String, bytes: Vec<u8>) {
        if !self.file_ready() {
            return;
        }
        if name.to_lowercase().ends_with(".now") {
            self.files.drop_pending = Some((name, bytes));
            self.request(Next::Dropped);
            return;
        }
        let at = self.snap_song(self.beat()).max(0.);
        let track = (self.view.track != 0).then_some(self.view.track);
        let sampler = self.files.sampler.take();
        if sampler
            .as_ref()
            .is_some_and(|s| s.revision != self.session.revision())
        {
            self.notify("Project changed before sample import");
            return;
        }
        if let Some(ids) = self.edit("Import media", |p| {
            import(p, vec![(name, bytes)], at, track, sampler)
        }) {
            self.import_finished(ids);
        }
    }
    fn import_finished(&mut self, ids: Vec<Id>) {
        if let Some(&id) = ids.first() {
            self.select(id);
            self.view.pane(Pane::Editor);
            self.view.arrangement.scroll_to = self.view.track;
            self.notify(format!("Imported {} clip(s)", ids.len()));
        } else {
            self.notify("Sample loaded");
        }
    }
    pub(super) fn show_export(&mut self) {
        if self.file_ready() {
            self.dialog = Some(Dialog::Export);
        }
    }
    pub(super) fn consolidate_clips(&mut self) {
        let ids = self.view.clips.iter().copied().collect::<Vec<_>>();
        let rate = self.audio.client.rate;
        self.process(Process::Consolidate, move |p, progress| {
            dsp::consolidate(p, &ids, rate, progress)
        });
    }
    pub(super) fn stretch_clip(&mut self, clip: Id, length: f64, pitch: f64) {
        self.process(Process::Stretch, move |p, progress| {
            dsp::stretch_audio(p, clip, length, pitch, progress)?;
            Ok(vec![clip])
        });
    }
    pub(super) fn bounce_in_place(&mut self, track: Id, tail: f64) {
        let rate = self.audio.client.rate;
        #[cfg(not(target_arch = "wasm32"))]
        let library = self.rack.library.clone();
        self.process(Process::Bounce, move |p, progress| {
            #[cfg(not(target_arch = "wasm32"))]
            let mut rack = crate::plugins::Rack::from_library(library);
            #[cfg(not(target_arch = "wasm32"))]
            let build = |p: &Project, sr| rack.compile(p, sr);
            #[cfg(target_arch = "wasm32")]
            let build = Graph::new;
            let clip = dsp::bounce_track(p, track, rate, tail, build, progress)?;
            Ok(vec![clip])
        });
    }
    fn process(
        &mut self,
        process: Process,
        op: impl FnOnce(&mut Project, &mut dyn FnMut(f32) -> bool) -> Result<Vec<Id>> + Send + 'static,
    ) {
        if !self.file_ready() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let revision = self.session.revision();
            let mut p = self.p().clone();
            self.files.run(process.progress(), move |cancel, progress| {
                let ids = op(&mut p, &mut |v| {
                    progress.store((v * 100.) as u32, Relaxed);
                    !cancel.load(Relaxed)
                })?;
                Ok(JobResult::Processed(p, revision, ids, process))
            });
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(ids) = self.edit(process.label(), |p| op(p, &mut |_| true)) {
            self.process_finished(ids, process);
        }
    }
    fn process_finished(&mut self, ids: Vec<Id>, process: Process) {
        if let Some(&id) = ids.first() {
            self.select(id);
            self.view.clips.extend(ids);
            self.view.pane(Pane::Editor);
            self.view.arrangement.scroll_to = self.view.track;
        }
        self.notify(process.message());
    }
    pub(super) fn measurement(&self) -> Measurement {
        Measurement {
            revision: self.session.revision(),
            track: (self.files.mode == ExportMode::Track).then_some(self.view.track),
            mode: self.files.mode,
            rate: self.export.rate,
            tail: self.export.tail,
        }
    }
    fn export_source(&self) -> Result<(Project, Bounce)> {
        let mode = self.files.mode;
        let mut settings = self.export;
        let mut p = self.p().clone();
        let only = self.view.track;
        if mode != ExportMode::Midi {
            settings.range = if mode == ExportMode::Loop {
                Some(p.cycle)
            } else {
                Some(Region {
                    start: 0.,
                    end: p.end(),
                })
            };
            settings.bounds(&p)?;
        }
        if mode == ExportMode::Track {
            p.isolate(only, true)?;
            ensure!(
                p.tracks.iter().any(|t| !t.clips.is_empty()),
                "no clips on selected track"
            );
        }
        Ok((p, settings))
    }
    pub(super) fn analyze_mix(&mut self) -> Result<()> {
        ensure!(
            self.file_ready(),
            "Wait for the current operation to finish"
        );
        let source = self.measurement();
        ensure!(source.mode.can_analyze(), "select a mix, loop or track");
        let (p, settings) = self.export_source()?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let library = self.rack.library.clone();
            self.files.run("Measuring levels", move |cancel, progress| {
                let mut rack = crate::plugins::Rack::from_library(library);
                let mut graph = rack.compile(&p, settings.rate)?;
                let analysis = settings.analyze(&mut graph, |fraction| {
                    progress.store((fraction * 100.) as u32, Relaxed);
                    !cancel.load(Relaxed)
                })?;
                Ok(JobResult::Analyzed(source, analysis))
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            web::begin(&p, settings, "", 0.)?;
            self.files.offline = Some(Offline::Analyze(source));
        }
        Ok(())
    }
    fn analysis_finished(&mut self, source: Measurement, levels: dsp::Analysis) {
        if self.measurement() != source || self.locked() || self.dialog.is_some() {
            self.error("Mix or selection changed. Measure the new mix before exporting.");
        } else {
            self.notify("Analysis ready · Matching changes this export only");
            self.dialog = Some(Dialog::levels(source, levels));
        }
    }
    pub(super) fn do_export(&mut self, gain_db: f64) -> Result<()> {
        ensure!(
            self.file_ready(),
            "Wait for the current operation to finish"
        );
        let mode = self.files.mode;
        let (p, settings) = self.export_source()?;
        let name = safe_name(&p.name);
        let midi = mode == ExportMode::Midi;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let library = self.rack.library.clone();
            let extension = if midi { "mid" } else { "wav" };
            let dialog = rfd::FileDialog::new();
            let path = if matches!(mode, ExportMode::Stems | ExportMode::Groups) {
                dialog
                    .set_title("Choose an empty folder for stems")
                    .pick_folder()
            } else {
                dialog
                    .set_file_name(format!("{name}.{extension}"))
                    .add_filter(if midi { "MIDI" } else { "WAV" }, &[extension])
                    .save_file()
            };
            let Some(path) = path else {
                return Ok(());
            };
            self.files.run("Exporting", move |cancel, progress| {
                if midi {
                    let bytes = midi::export(&p)?;
                    storage::atomic(&path, true, |out| Ok(out.write_all(&bytes)?))?;
                } else if matches!(mode, ExportMode::Stems | ExportMode::Groups) {
                    let mut paths = vec![];
                    for (i, t) in p.tracks.iter().enumerate() {
                        if (mode == ExportMode::Stems && t.is_bus())
                            || (mode == ExportMode::Groups && t.output != 0)
                        {
                            continue;
                        }
                        let file = path.join(format!("{:02} - {}.wav", i + 1, safe_name(&t.name)));
                        ensure!(
                            !file.exists(),
                            "a stem already exists, choose another folder"
                        );
                        paths.push((file, t.id));
                    }
                    let n = paths.len() as f32;
                    for (i, (file, track)) in paths.iter().enumerate() {
                        let mut isolated = p.clone();
                        isolated.master_db = 0.;
                        isolated.master_fx.clear();
                        isolated.isolate(*track, true)?;
                        let mut rack = crate::plugins::Rack::from_library(library.clone());
                        let mut graph = rack.compile(&isolated, settings.rate)?;
                        storage::bounce(file, &mut graph, settings, 0., false, |fraction| {
                            progress.store(((i as f32 + fraction) * 100. / n) as u32, Relaxed);
                            !cancel.load(Relaxed)
                        })?;
                    }
                } else {
                    let mut rack = crate::plugins::Rack::from_library(library);
                    let mut graph = rack.compile(&p, settings.rate)?;
                    storage::bounce(&path, &mut graph, settings, gain_db, true, |fraction| {
                        progress.store((fraction * 100.) as u32, Relaxed);
                        !cancel.load(Relaxed)
                    })?;
                }
                Ok(JobResult::Exported(path.display().to_string()))
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            if midi {
                web::download(&format!("{name}.mid"), &midi::export(&p)?);
                self.notify("Export download ready");
            } else {
                ensure!(
                    !matches!(mode, ExportMode::Stems | ExportMode::Groups),
                    "export stems in the desktop app"
                );
                let (_, frames) = settings.bounds(&p)?;
                ensure!(
                    frames * settings.format.bits() as u64 / 4 <= 256 * 1024 * 1024,
                    "web export exceeds 256 MiB, use a shorter range"
                );
                web::begin(&p, settings, &format!("{name}.wav"), gain_db)?;
                self.files.offline = Some(Offline::Write);
            }
        }
        Ok(())
    }
    pub(super) fn poll_files(&mut self, ctx: &egui::Context) {
        if self.allow_quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() && self.file_ready() {
            #[cfg(not(target_arch = "wasm32"))]
            let mut media = vec![];
            for f in dropped {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = f.path {
                    if path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("now"))
                    {
                        if let Some(bytes) = self.check(storage::read_media(&path)) {
                            self.accept_data("Project.now".into(), bytes);
                        }
                        break;
                    }
                    media.push(path);
                    continue;
                }
                if let Some(bytes) = f.bytes {
                    self.accept_data(f.name, bytes.to_vec());
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            if !media.is_empty() {
                self.import_paths(media);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let error = web::fileError();
            if !error.is_empty() {
                self.files.sampler = None;
                if error != "cancelled" {
                    self.error(error);
                }
            }
            let name = web::fileName();
            if !name.is_empty() {
                self.accept_data(name, web::fileData().to_vec());
            }
            if let Some(job) = self.files.offline.take() {
                match web::status() {
                    Ok(_) if ctx.input(|i| i.key_pressed(Key::Escape)) => self.notify("Cancelled"),
                    Ok(web::Status::Progress(progress)) => {
                        let label = match job {
                            Offline::Analyze(_) => "Measuring levels",
                            Offline::Write => "Exporting",
                        };
                        self.notify(format!("{label}  {progress}%   ·   Esc to cancel"));
                        self.files.offline = Some(job);
                    }
                    Ok(web::Status::Analysis(analysis)) => {
                        if let Offline::Analyze(source) = job {
                            self.analysis_finished(source, analysis);
                        }
                    }
                    Ok(web::Status::Done) => self.notify("Export download ready"),
                    Ok(web::Status::Error(error)) => self.error(error),
                    Err(e) => self.error(format!("{e:#}")),
                }
                if self.files.offline.is_none() {
                    web::stopOffline();
                }
            }
            web::setDirty(self.session.dirty() || self.locked() || self.files.busy());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(job) = self.files.job.take() {
                match job.result.try_recv() {
                    Ok(Ok(result)) => match result {
                        JobResult::Saved(path, checkpoint, next) => {
                            self.files.path = Some(path);
                            self.session.saved_checkpoint(checkpoint);
                            if self.session.dirty() || self.locked() {
                                self.notify("Snapshot saved. Newer changes are still open.");
                            } else {
                                self.notify("Project saved");
                                if let Some(next) = next {
                                    self.proceed(next);
                                }
                            }
                        }
                        JobResult::Opened(project, path, revision) => {
                            if self.can_replace(revision) {
                                let recovered = path.is_none();
                                self.open_project(project, recovered);
                                self.files.path = path;
                                self.notify(if recovered {
                                    "Backup recovered · Save a copy to keep it"
                                } else {
                                    "Project opened"
                                });
                            } else {
                                self.error(
                                    "Project changed while opening. Your edits have been kept.",
                                );
                            }
                        }
                        JobResult::Imported(project, revision, clips) => {
                            if self.session.revision() == revision && !self.locked() {
                                if self
                                    .edit("Import media", |p| {
                                        *p = project;
                                        Ok(())
                                    })
                                    .is_some()
                                {
                                    self.import_finished(clips);
                                }
                            } else {
                                self.error("Session changed during import. Please import again.");
                            }
                        }
                        JobResult::Processed(project, revision, ids, process) => {
                            if self.session.check_revision(Some(revision)).is_err() || self.locked()
                            {
                                self.error(
                                    "Project changed during processing. Your edits are intact.",
                                );
                            } else if self
                                .edit(process.label(), |p| {
                                    *p = project;
                                    Ok(())
                                })
                                .is_some()
                            {
                                self.process_finished(ids, process);
                            }
                        }
                        JobResult::Analyzed(source, levels) => {
                            self.analysis_finished(source, levels)
                        }
                        JobResult::Exported(path) => self.notify(format!("Exported {path}")),
                    },
                    Ok(Err(e)) => self.error(format!("{e:#}")),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.error("File operation interrupted")
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        let progress = job.progress.load(Relaxed);
                        let label = if matches!(
                            job.name,
                            "Exporting"
                                | "Measuring levels"
                                | "Bouncing track"
                                | "Stretching audio"
                                | "Joining clips"
                        ) {
                            format!("{}  {progress}%   ·   Esc to cancel", job.name)
                        } else {
                            format!("{}…", job.name)
                        };
                        if ctx.input(|i| i.key_pressed(Key::Escape)) {
                            job.cancel.store(true, Relaxed);
                        }
                        self.notify(label);
                        self.files.job = Some(job);
                    }
                }
            }
        }
        self.poll_recovery();
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use js_sys::Float32Array;
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(module = "/web/bridge.js")]
    extern "C" {
        pub fn pickFile(accept: &str);
        pub fn fileError() -> String;
        pub fn fileName() -> String;
        pub fn fileData() -> js_sys::Uint8Array;
        pub fn download(name: &str, bytes: &[u8]);
        pub fn setDirty(value: bool);
        #[wasm_bindgen(catch)]
        fn startOffline(
            project: &str,
            settings: &str,
            name: &str,
            gain: f64,
        ) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(catch)]
        fn offlineSource(id: u64, pcm: Float32Array) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(catch)]
        fn runOffline() -> std::result::Result<(), JsValue>;
        fn offlineStatus() -> String;
        pub fn stopOffline();
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum Status {
        Progress(u32),
        Analysis(dsp::Analysis),
        Error(String),
        Done,
    }
    pub(super) fn status() -> Result<Status> {
        Ok(serde_json::from_str(&offlineStatus())?)
    }
    pub(super) fn begin(project: &Project, settings: Bounce, name: &str, gain: f64) -> Result<()> {
        let json = serde_json::to_string(project)?;
        let options = serde_json::to_string(&settings)?;
        let start = || {
            startOffline(&json, &options, name, gain)?;
            for (&id, s) in &project.assets {
                offlineSource(id, Float32Array::from(s.frames.as_flattened()))?;
            }
            runOffline()
        };
        start().map_err(|error| {
            stopOffline();
            anyhow::anyhow!("Could not start offline rendering · {error:?}")
        })
    }
}
