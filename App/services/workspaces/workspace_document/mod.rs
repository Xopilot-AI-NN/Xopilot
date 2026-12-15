//! Файлы Workbench. Текст — исходник, а не HTML для вставки в WebView.
#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
use anyhow::Result;
#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Document {
    Text {
        text: String,
        revision: String,
        markdown: bool,
    },
    Metadata {
        bytes: u64,
    },
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
pub fn list(_root: &Path) -> Result<Vec<String>> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Desktop (Linux и Windows)"
    )
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
pub fn open(_root: &Path, _path: &str) -> Result<Document> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Desktop (Linux и Windows)"
    )
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
pub fn save(
    _root: &Path,
    _path: &str,
    _draft: &str,
    _expected: &str,
) -> Result<String> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Desktop (Linux и Windows)"
    )
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod shared;

#[cfg(target_os = "linux")]
pub(super) use linux::valid_path;
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    FileChange, change, list_tree, preview_html,
};
#[cfg(target_os = "linux")]
pub use linux::{list, open, save};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
pub(super) use windows::valid_path;
#[cfg(target_os = "windows")]
pub(crate) use windows::{
    FileChange, change, list_tree, preview_html,
};
#[cfg(target_os = "windows")]
pub use windows::{list, open, save};

#[cfg(target_os = "windows")]
mod windows;
