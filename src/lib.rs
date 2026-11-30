pub mod app;
pub mod config;
pub mod cover;
pub mod model;
pub mod platform;
pub mod presence;
pub mod selection;
#[cfg(target_os = "macos")]
pub mod tray;
#[cfg(target_os = "macos")]
mod tray_events;
#[cfg(any(target_os = "macos", test))]
mod tray_pixels;
