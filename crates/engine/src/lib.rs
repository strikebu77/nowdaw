//! NowDAW's platform-neutral project model, editing, import/export and audio engine.
//! Times are quarter-note beats, pitches and velocities are MIDI values, levels are dB.
#![forbid(unsafe_code)]

mod automation;
pub use automation::*;
mod arrangement;
pub use arrangement::SectionAction;
mod composition;
pub use composition::*;
mod crossfade;
pub use crossfade::*;
mod performance;
pub use performance::*;
mod sampler;
pub use sampler::*;
mod waveform;
pub use waveform::Waveform;
mod model;
mod takes;
pub use takes::*;
mod tempo;
pub use tempo::*;
mod meter;
pub use meter::*;
mod routing;
pub use model::*;
mod session;
pub use session::*;
mod linked;
pub use linked::edit_schema;
mod files;
pub use files::*;
pub mod dsp;
pub mod midi;
mod starter;
pub use starter::starter;
