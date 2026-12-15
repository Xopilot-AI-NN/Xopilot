// Описание: Windows-реализация безопасного доступа к документам Workbench.
mod read;
mod tree;
mod write;

#[cfg(test)]
mod tests;

pub use read::open;
pub use tree::list;
pub(in crate::services) use tree::valid_path;
pub(crate) use tree::{
    FileChange, change, list_tree, preview_html,
};
pub use write::save;
