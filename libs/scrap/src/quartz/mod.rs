pub use self::capturer::Capturer;
pub use self::config::Config;
pub use self::display::Display;
pub use self::ffi::{CGError, PixelFormat};
pub use self::frame::Frame;

mod capturer;
mod config;
mod display;
pub mod ffi;
mod frame;
pub mod vt_annexb;
pub mod vt_encoder;
pub mod vt_ffi;
mod vt_session;

use std::sync::atomic::{AtomicBool, Ordering};

static ENABLE_RETINA: AtomicBool = AtomicBool::new(true);

/// Whether the capture path should use the Retina backing scale.
///
/// `src/server.rs` lowers it to `false` while more than one video service is
/// running, because the extra resolution costs one full frame of memory
/// bandwidth per display.
pub fn enable_retina() -> bool {
    ENABLE_RETINA.load(Ordering::Relaxed)
}

pub fn set_enable_retina(enabled: bool) {
    ENABLE_RETINA.store(enabled, Ordering::Relaxed);
}
