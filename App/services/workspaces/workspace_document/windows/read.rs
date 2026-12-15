// Описание: Чтение документов Workbench на Windows и вычисление ревизий.
use super::super::{
    Document,
    shared::{editable_text, text_kind},
};
use super::tree::valid_path;
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{
        FileStat, ProjectRoot, fstat, same_version,
    },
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
) -> Result<(Document, File, FileStat)> {
    let (target, stat) = project.regular_file(path)?;
    let size = stat.size;
    let mut document = Document::Metadata { bytes: size };
    if let Some(markdown) = text_kind(path)
        && size <= MAX_FILE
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
                &fstat(&project.resolve(path, false)?)?
            ),
            "Файл изменился при открытии"
        );
    }
    Ok((document, target, stat))
}

pub(super) fn revision(
    text: &str,
    stat: &FileStat,
) -> String {
    let mut hash = Sha256::new();
    hash.update(fingerprint(text));
    hash.update(stat.volume_serial.to_le_bytes());
    hash.update(stat.file_index_high.to_le_bytes());
    hash.update(stat.file_index_low.to_le_bytes());
    hash.update(stat.attributes.to_le_bytes());
    hash.update(stat.last_write_high.to_le_bytes());
    hash.update(stat.last_write_low.to_le_bytes());
    hash.update(stat.creation_high.to_le_bytes());
    hash.update(stat.creation_low.to_le_bytes());
    hex::encode(hash.finalize())
}
