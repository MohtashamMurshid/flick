//! AccessKit publication for Windows UI Automation and Linux AT-SPI.
#[cfg(any(windows, target_os = "linux"))]
mod bridge;
mod translation;

#[cfg(any(windows, target_os = "linux"))]
pub(crate) use bridge::Bridge;
