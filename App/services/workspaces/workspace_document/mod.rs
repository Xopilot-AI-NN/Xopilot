//! Файлы Workbench. Текст — исходник, а не HTML для вставки в WebView.
#[cfg(not(target_os = "linux"))]
use anyhow::Result;
#[cfg(not(target_os = "linux"))]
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

#[cfg(not(target_os = "linux"))]
pub fn list(_root: &Path) -> Result<Vec<String>> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

#[cfg(not(target_os = "linux"))]
pub fn open(_root: &Path, _path: &str) -> Result<Document> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

#[cfg(not(target_os = "linux"))]
pub fn save(
    _root: &Path,
    _path: &str,
    _draft: &str,
    _expected: &str,
) -> Result<String> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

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
