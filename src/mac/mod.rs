//! macOS support. The app logic is shared with Windows and written against a small subset of
//! the Win32 API (window messages, timers, GDI text, edit boxes). `w32` provides that subset on
//! macOS on top of winit (window, input), softbuffer (pixels on screen) and Core Text (text),
//! so the Windows code paths stay exactly as they are.

pub mod edit;
pub mod platform;
pub mod shell;
mod text;
pub mod w32;
