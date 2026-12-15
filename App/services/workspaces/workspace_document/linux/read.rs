// Описание: Чтение документов Workbench, определение текстовых форматов и вычисление ревизий.
use super::super::{
    Document,
    shared::{editable_text, text_kind},
};
use super::tree::valid_path;
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{ProjectRoot, fstat, same_version},
    project_tools::fingerprint,
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path};

pub fn open(root: &Path, path: &str) -> Result<Document> {
    ensure!(
        valid_path(path),
        "Некорректный путь Workbench"
    );
    let project = ProjectRoot::new(root)?;
    let (document, _, _) = read_document(&project, path)?;
    project.verify_root(root)?;
    Ok(document)
}

pub(super) fn read_document(
    project: &ProjectRoot,
    path: &str,
) -> Result<(Document, File, libc::stat)> {
    let (target, stat) = project.regular_file(path)?;
    let size = u64::try_from(stat.st_size)?;
    let mut document = Document::Metadata { bytes: size };
    if let Some(markdown) = text_kind(path)
        && size <= MAX_FILE
        && stat.st_mode
            & (0o111 | libc::S_ISUID | libc::S_ISGID)
            == 0
    {
        let bytes = project.read_bytes(
            path,
            &target,
            &stat,
            MAX_FILE as usize,
        )?;
        if let Ok(text) = String::from_utf8(bytes)
            && editable_text(&text)
        {
            document = Document::Text {
                revision: revision(&text, &stat),
                text,
                markdown,
            };
        }
    }
    if matches!(document, Document::Metadata { .. }) {
        ensure!(
            same_version(
                &stat,
                &fstat(&project.resolve(path, 0)?)?
            ),
            "Файл изменился при открытии"
        );
    }
    Ok((document, target, stat))
}

pub(super) fn revision(
    text: &str,
    stat: &libc::stat,
) -> String {
    let mut hash = Sha256::new();
    hash.update(fingerprint(text));
    hash.update(stat.st_dev.to_le_bytes());
    hash.update(stat.st_ino.to_le_bytes());
    hash.update(stat.st_mode.to_le_bytes());
    hash.update(stat.st_mtime.to_le_bytes());
    hash.update(stat.st_mtime_nsec.to_le_bytes());
    hash.update(stat.st_ctime.to_le_bytes());
    hash.update(stat.st_ctime_nsec.to_le_bytes());
    hex::encode(hash.finalize())
}
