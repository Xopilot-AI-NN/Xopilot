use std::io::{Cursor, Read};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use image::{
    ImageDecoder, Limits, codecs::png::PngDecoder,
};
use serde::{Deserialize, Serialize};

#[path = "pet_library.rs"]
pub(crate) mod library;

const MAX_PNG: usize = 4 * 1024 * 1024;
const MAX_JSON: usize = 16 * 1024;
const MAX_PIXELS: u64 = 2048 * 2048;
const MAX_PNG_GRID_SIDE: u32 = 4096;
const MAX_PNG_GRID_FRAME: u32 = 256;

#[derive(
    Clone, Debug, Deserialize, PartialEq, Eq, Serialize,
)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub frame_width: u32,
    pub frame_height: u32,
    pub walk: Clip,
    pub idle: Clip,
    pub sleep: Clip,
}

#[derive(
    Clone, Debug, Deserialize, PartialEq, Eq, Serialize,
)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clip {
    pub fps: u32,
    pub frames: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub width: u32,
    pub height: u32,
    pub manifest: Manifest,
}

#[derive(Clone, Debug)]
pub(crate) struct Grid {
    pub columns: u32,
    pub rows: u32,
    pub idle: Clip,
    pub walk: Clip,
    pub sleep: Clip,
}

#[derive(Clone, Debug)]

pub(crate) enum PngLayout {
    Manual(Grid),
    Grid8x11,
}

impl PngLayout {
    fn manifest(
        self,
        width: u32,
        height: u32,
    ) -> Result<Manifest> {
        let grid = match self {
            Self::Manual(grid) => grid,
            Self::Grid8x11 => {
                ensure!(
                    (width, height) == (1536, 2288),
                    "Для пресета Сетка 8 × 11 нужен PNG 1536 × 2288"
                );
                Grid {
                    columns: 8,
                    rows: 11,
                    idle: Clip {
                        fps: 4,
                        frames: (0..6).collect(),
                    },
                    walk: Clip {
                        fps: 8,
                        frames: (8..16).collect(),
                    },
                    sleep: Clip {
                        fps: 2,
                        frames: (24..28).collect(),
                    },
                }
            }
        };
        ensure!(
            grid.columns > 0
                && grid.rows > 0
                && width.is_multiple_of(grid.columns)
                && height.is_multiple_of(grid.rows),
            "Размер PNG должен целиком делиться на указанное число столбцов и строк"
        );
        Ok(Manifest {
            frame_width: width / grid.columns,
            frame_height: height / grid.rows,
            idle: grid.idle,
            walk: grid.walk,
            sleep: grid.sleep,
        })
    }
}

pub(crate) fn import_png(
    png: &Path,
    layout: PngLayout,
) -> Result<(Vec<u8>, Layout)> {
    let png = read_png(png)?;
    let layout = validate_with(
        &png,
        MAX_PNG_GRID_SIDE,
        MAX_PNG_GRID_FRAME,
        |w, h| layout.manifest(w, h),
    )?;
    Ok((png, layout))
}

pub(crate) fn import(
    png: &Path,
    json: &Path,
) -> Result<(Vec<u8>, Layout)> {
    let json = read_limited(json, MAX_JSON).context(
        "Не удалось прочитать JSON (лимит 16 КиБ)",
    )?;
    let png = read_png(png)?;
    let layout = validate(&png, &json)?;
    Ok((png, layout))
}

pub(crate) fn read_png(path: &Path) -> Result<Vec<u8>> {
    read_limited(path, MAX_PNG)
        .context("Не удалось прочитать PNG (лимит 4 МиБ)")
}

pub(crate) fn read_limited(
    path: &Path,
    limit: usize,
) -> Result<Vec<u8>> {
    ensure!(
        path.metadata()?.is_file(),
        "Нужен обычный файл"
    );
    let mut contents = Vec::new();
    std::fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut contents)?;
    ensure!(
        contents.len() <= limit,
        "Файл слишком большой"
    );
    Ok(contents)
}

pub(crate) fn validate(
    png: &[u8],
    json: &[u8],
) -> Result<Layout> {
    ensure!(json.len() <= MAX_JSON, "JSON больше 16 КиБ");
    let manifest: Manifest =
        serde_json::from_slice(json)
            .context("Неверный формат JSON атласа")?;
    validate_with(png, 2048, 128, |_, _| Ok(manifest))
}

fn validate_stored(
    png: &[u8],
    manifest: Manifest,
) -> Result<Layout> {
    validate_with(
        png,
        MAX_PNG_GRID_SIDE,
        MAX_PNG_GRID_FRAME,
        |_, _| Ok(manifest),
    )
}

fn validate_with(
    png: &[u8],
    max_side: u32,
    max_frame: u32,
    manifest: impl FnOnce(u32, u32) -> Result<Manifest>,
) -> Result<Layout> {
    ensure!(png.len() <= MAX_PNG, "PNG больше 4 МиБ");
    ensure!(
        png.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82"),
        "В PNG отсутствует завершающий блок IEND"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(40 * 1024 * 1024);
    let decoder = PngDecoder::with_limits(
        Cursor::new(png),
        limits,
    )
    .with_context(|| format!("Ожидается PNG со сторонами не больше {max_side} пикселей"))?;
    ensure!(
        !decoder.is_apng()?,
        "Нужен статический PNG, а не APNG"
    );
    let (width, height) = decoder.dimensions();
    // Длинная сторона может быть больше 2048 без увеличения лимита декодированных пикселей.
    ensure!(
        u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "В PNG слишком много пикселей"
    );
    let manifest = manifest(width, height)?;
    let fw = manifest.frame_width;
    let fh = manifest.frame_height;
    ensure!(
        (8..=max_frame).contains(&fw)
            && (8..=max_frame).contains(&fh),
        "Размер кадра: от 8 до {max_frame} пикселей по каждой оси"
    );
    ensure!(
        width % fw == 0 && height % fh == 0,
        "PNG должен целиком делиться на кадры указанного размера"
    );
    let cells = (width / fw) * (height / fh);
    for (name, clip) in [
        ("walk", &manifest.walk),
        ("idle", &manifest.idle),
        ("sleep", &manifest.sleep),
    ] {
        ensure!(
            (1..=24).contains(&clip.fps),
            "{name}: fps должен быть от 1 до 24"
        );
        ensure!(
            (1..=32).contains(&clip.frames.len()),
            "{name}: нужно от 1 до 32 кадров"
        );
        ensure!(
            clip.frames.iter().all(|&frame| frame < cells),
            "{name}: номер кадра выходит за пределы PNG (кадры считаются с нуля)"
        );
    }
    let mut decoded =
        vec![0; decoder.total_bytes() as usize];
    decoder
        .read_image(&mut decoded)
        .context("Повреждённые пиксели PNG")?;
    Ok(Layout {
        width,
        height,
        manifest,
    })
}
