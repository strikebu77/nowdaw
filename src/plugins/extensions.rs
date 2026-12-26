use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clack_extensions::{
    gui::{GuiApiType, GuiConfiguration, GuiSize, HostGuiImpl, PluginGui},
    state::PluginState,
    thread_check::HostThreadCheckImpl,
};
use std::{
    cell::Cell,
    io::{self, Write},
    sync::Arc,
    thread,
};

thread_local! { static PROCESSING: Cell<bool> = const { Cell::new(false) }; }
pub(super) struct Processing(bool);
impl Processing {
    pub fn enter() -> Self {
        Self(PROCESSING.replace(true))
    }
}
impl Drop for Processing {
    fn drop(&mut self) {
        PROCESSING.set(self.0);
    }
}
impl HostThreadCheckImpl for Requests {
    fn is_main_thread(&self) -> bool {
        self.main == Some(thread::current().id())
    }
    fn is_audio_thread(&self) -> bool {
        PROCESSING.get()
    }
}

pub(super) const STATE_LIMIT: usize = 8 * 1024 * 1024;
#[derive(Default)]
struct StateWriter(Vec<u8>);
impl Write for StateWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > STATE_LIMIT - self.0.len() {
            return Err(io::Error::other("CLAP state exceeds 8 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(super) fn save_state(instance: &mut Instance) -> Result<Option<Arc<str>>> {
    let h = instance.plugin_handle();
    let Some(state) = h.get_extension::<PluginState>() else {
        return Ok(None);
    };
    let mut buffer = StateWriter::default();
    state
        .save(&h, &mut buffer)
        .context("could not save CLAP state (limit 8 MiB)")?;
    Ok(Some(STANDARD.encode(buffer.0).into()))
}
pub(super) fn restore_state(instance: &mut Instance, state: Option<&str>) -> Result<()> {
    let Some(data) = state else { return Ok(()) };
    ensure!(
        data.len() <= STATE_LIMIT.div_ceil(3) * 4,
        "oversized CLAP state"
    );
    let bytes = STANDARD
        .decode(data)
        .context("invalid CLAP state encoding")?;
    ensure!(bytes.len() <= STATE_LIMIT, "oversized CLAP state");
    let h = instance.plugin_handle();
    h.get_extension::<PluginState>()
        .context("plugin state extension unavailable")?
        .load(&h, &mut bytes.as_slice())
        .context("could not restore CLAP state")?;
    Ok(())
}

impl HostGuiImpl for Requests {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, _: GuiSize) -> Result<(), HostError> {
        Err(HostError::Message("Only floating editors are supported"))
    }
    fn request_show(&self) -> Result<(), HostError> {
        Err(HostError::Message("Open the editor from Devices"))
    }
    fn request_hide(&self) -> Result<(), HostError> {
        self.gui_closed.store(true, Release);
        Ok(())
    }
    fn closed(&self, was_destroyed: bool) {
        self.gui_destroyed.store(was_destroyed, Release);
        self.gui_closed.store(true, Release);
    }
}
fn configuration(
    gui: &PluginGui,
    h: &PluginMainThreadHandle<'_>,
) -> Option<GuiConfiguration<'static>> {
    let preferred = gui
        .get_preferred_api(h)
        .and_then(|c| c.api_type.to_standard_api());
    #[cfg(target_os = "macos")]
    let native = [GuiApiType::COCOA];
    #[cfg(target_os = "windows")]
    let native = [GuiApiType::WIN32];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let native = [GuiApiType::X11, GuiApiType::WAYLAND];
    preferred
        .into_iter()
        .filter(|v| native.contains(v))
        .chain(native)
        .map(|api_type| GuiConfiguration {
            api_type,
            is_floating: true,
        })
        .find(|&config| gui.is_api_supported(h, config))
}
impl Active {
    pub(super) fn close(&mut self) {
        if !self.editor {
            return;
        }
        self.editor = false;
        let destroyed = self
            .instance
            .access_shared_handler(|r| r.gui_destroyed.swap(false, AcqRel));
        let h = self.instance.plugin_handle();
        if let Some(gui) = h.get_extension::<PluginGui>() {
            if !destroyed {
                let _ = gui.hide(&h);
            }
            gui.destroy(&h);
        }
    }
}
impl Rack {
    pub fn has_editor(&mut self, id: Id) -> bool {
        let Some(active) = self.active.get_mut(&id) else {
            return false;
        };
        let h = active.instance.plugin_handle();
        h.get_extension::<PluginGui>()
            .is_some_and(|gui| configuration(&gui, &h).is_some())
    }
    pub fn open_editor(&mut self, id: Id, name: &str) -> Result<()> {
        let active = self.active.get_mut(&id).context("plugin not active")?;
        ensure!(!active.editor, "editor already open");
        active.instance.access_shared_handler(|r| {
            r.gui_closed.store(false, Release);
            r.gui_destroyed.store(false, Release);
        });
        let h = active.instance.plugin_handle();
        let gui = h
            .get_extension::<PluginGui>()
            .context("plugin has no native editor")?;
        let config =
            configuration(&gui, &h).context("plugin has no floating editor on this platform")?;
        gui.create(&h, config)?;
        if let Ok(title) = CString::new(name) {
            gui.suggest_title(&h, &title);
        }
        if let Err(error) = gui.show(&h) {
            gui.destroy(&h);
            return Err(error.into());
        }
        active.editor = true;
        Ok(())
    }
    pub fn editor_closed(&self, id: Id) -> bool {
        self.active.get(&id).is_none_or(|a| {
            !a.editor
                || a.instance
                    .access_shared_handler(|r| r.gui_closed.load(Acquire))
        })
    }
    /// Snapshot inside the editor's undo boundary. CLAP state can include
    /// things (such as a wavetable) that have no public parameter.
    pub fn snapshot(&mut self, id: Id, model: &External) -> Result<External> {
        let active = self.active.get_mut(&id).context("plugin not active")?;
        ensure!(
            active.path == model.path && active.id == model.identifier,
            "plugin changed"
        );
        let mut next = model.clone();
        next.params = parameters(&mut active.instance)?;
        for original in model.params.iter().filter(|p| !p.automation.is_empty()) {
            let param = next
                .params
                .iter_mut()
                .find(|p| p.id == original.id && p.automatable)
                .context("plugin changed an automated parameter")?;
            param.automation = original.automation.clone();
        }
        next.state = save_state(&mut active.instance)?;
        Ok(next)
    }
    pub fn close_editor(&mut self, id: Id, keep: bool) {
        if let Some(active) = self.active.get_mut(&id) {
            active.close();
            // Cancel must also roll back changes to private, non-parameter state.
            if !keep {
                active
                    .instance
                    .access_shared_handler(|r| r.restart.store(true, Release));
            }
        }
    }
}
impl Drop for Rack {
    fn drop(&mut self) {
        for active in self.active.values_mut() {
            active.close();
        }
    }
}

impl clack_extensions::params::HostParamsImplShared for Requests {
    fn request_flush(&self) {
        self.flush.store(true, Release);
    }
}
impl clack_extensions::params::HostParamsImplMainThread for Main<'_> {
    fn rescan(&self, flags: clack_extensions::params::ParamRescanFlags) {
        if flags.contains(clack_extensions::params::ParamRescanFlags::ALL) {
            self.0.restart.store(true, Release);
        }
    }
    fn clear(&self, _: ClapId, _: clack_extensions::params::ParamClearFlags) {}
}
impl clack_extensions::latency::HostLatencyImpl for Main<'_> {
    fn changed(&self) {
        self.0.latency_changed.store(true, Release);
    }
}
