#[path = "../app/shared/pet_atlas.rs"]
mod atlas;

use std::io::Cursor;

use image::{DynamicImage, ImageFormat};
use serde_json::{Value, json};
use xopilot::services;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::new_rgba8(width, height)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn manifest() -> Value {
    json!({
        "frame_width": 16, "frame_height": 24,
        "walk": { "fps": 8, "frames": [0, 1] },
        "idle": { "fps": 3, "frames": [2] },
        "sleep": { "fps": 1, "frames": [3] }
    })
}

#[test]
fn imports_rectangular_grid() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("atlas.png");
    let metadata = dir.path().join("atlas.json");
    let expected = png(32, 48);
    std::fs::write(&image, &expected).unwrap();
    std::fs::write(&metadata, manifest().to_string())
        .unwrap();
    let (bytes, layout) =
        atlas::import(&image, &metadata).unwrap();
    assert_eq!(bytes, expected);
    assert_eq!((layout.width, layout.height), (32, 48));
    assert_eq!(layout.manifest.sleep.frames, [3]);
}

#[test]
fn rejects_invalid_structure_or_out_of_range_frames() {
    let image = png(32, 48);
    for (field, invalid) in [
        ("frame_width", json!(0)),
        ("frame_width", json!(9)),
        ("frame_height", json!(129)),
        ("idle", json!({"fps": 0, "frames": [0]})),
        ("idle", json!({"fps": 25, "frames": [0]})),
        ("walk", json!({"fps": 8, "frames": []})),
        ("walk", json!({"fps": 8, "frames": vec![0; 33]})),
        ("sleep", json!({"fps": 3, "frames": [4]})),
        ("sleep", json!({"fps": 3, "frames": [-1]})),
        ("unknown", json!(true)),
    ] {
        let mut data = manifest();
        data[field] = invalid;
        assert!(
            atlas::validate(
                &image,
                data.to_string().as_bytes()
            )
            .is_err(),
            "{data}"
        );
    }
    let mut missing = manifest();
    missing.as_object_mut().unwrap().remove("sleep");
    assert!(
        atlas::validate(
            &image,
            missing.to_string().as_bytes()
        )
        .is_err()
    );
    assert!(atlas::validate(&image, b"{invalid").is_err());
}

#[test]
fn rejects_truncated_corrupt_or_oversized_input() {
    let metadata = manifest().to_string();
    let image = png(32, 48);
    let mut corrupt = image.clone();
    let idat = corrupt
        .windows(4)
        .position(|bytes| bytes == b"IDAT")
        .unwrap();
    corrupt[idat + 4] ^= 0xff;
    for bad in
        [&image[..image.len() - 12], &corrupt, b"not a PNG"]
    {
        assert!(
            atlas::validate(bad, metadata.as_bytes())
                .is_err()
        );
    }
    assert!(
        atlas::validate(
            &png(2064, 48),
            metadata.as_bytes()
        )
        .is_err()
    );
    assert!(
        atlas::validate(&image, &vec![b' '; 16 * 1024 + 1])
            .is_err()
    );
    let dir = tempfile::tempdir().unwrap();
    let too_large = dir.path().join("oversized.png");
    let json = dir.path().join("atlas.json");
    std::fs::File::create(&too_large)
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    std::fs::write(&json, metadata).unwrap();
    assert!(atlas::import(&too_large, &json).is_err());
}

fn manual_grid() -> atlas::Grid {
    atlas::Grid {
        columns: 2,
        rows: 2,
        idle: atlas::Clip {
            fps: 3,
            frames: vec![0],
        },
        walk: atlas::Clip {
            fps: 8,
            frames: vec![1, 2],
        },
        sleep: atlas::Clip {
            fps: 1,
            frames: vec![3],
        },
    }
}

#[test]
fn imports_png_with_manual_grid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manual.png");
    let expected = png(32, 48);
    std::fs::write(&path, &expected).unwrap();
    let (bytes, layout) = atlas::import_png(
        &path,
        atlas::PngLayout::Manual(manual_grid()),
    )
    .unwrap();
    assert_eq!(bytes, expected);
    assert_eq!(
        (
            layout.manifest.frame_width,
            layout.manifest.frame_height
        ),
        (16, 24)
    );
    assert_eq!(layout.manifest.walk.frames, [1, 2]);
    for (columns, rows) in
        [(0, 2), (2, 0), (3, 2), (2, 5), (32, 48)]
    {
        let grid = atlas::Grid {
            columns,
            rows,
            ..manual_grid()
        };
        assert!(
            atlas::import_png(
                &path,
                atlas::PngLayout::Manual(grid)
            )
            .is_err()
        );
    }
    let mut grid = manual_grid();
    grid.sleep.frames = vec![4];
    assert!(
        atlas::import_png(
            &path,
            atlas::PngLayout::Manual(grid)
        )
        .is_err()
    );
    std::fs::write(&path, b"not a PNG").unwrap();
    assert!(
        atlas::import_png(
            &path,
            atlas::PngLayout::Manual(manual_grid())
        )
        .is_err()
    );
}

#[test]
fn imports_grid_8x11_at_exact_dimensions() {
    if let Some(path) =
        std::env::var_os("XOPILOT_PET_ATLAS_8X11")
    {
        let (_, supplied) = atlas::import_png(
            std::path::Path::new(&path),
            atlas::PngLayout::Grid8x11,
        )
        .expect("supplied Сетка 8 × 11 atlas");
        assert_eq!(
            (
                supplied.manifest.frame_width,
                supplied.manifest.frame_height
            ),
            (192, 208)
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.png");
    std::fs::write(&path, png(1536, 2288)).unwrap();
    let (_, layout) = atlas::import_png(
        &path,
        atlas::PngLayout::Grid8x11,
    )
    .unwrap();
    let manifest = layout.manifest;
    assert_eq!((layout.width, layout.height), (1536, 2288));
    assert_eq!(
        (manifest.frame_width, manifest.frame_height),
        (192, 208)
    );
    assert_eq!(manifest.idle.frames, [0, 1, 2, 3, 4, 5]);
    assert_eq!(
        manifest.walk.frames,
        [8, 9, 10, 11, 12, 13, 14, 15]
    );
    assert_eq!(manifest.sleep.frames, [24, 25, 26, 27]);

    std::fs::write(&path, png(32, 44)).unwrap();
    assert!(
        atlas::import_png(
            &path,
            atlas::PngLayout::Grid8x11
        )
        .is_err()
    );
    std::fs::write(&path, png(2048, 2080)).unwrap();
    let grid = atlas::Grid {
        columns: 16,
        rows: 10,
        ..manual_grid()
    };
    assert!(
        atlas::import_png(
            &path,
            atlas::PngLayout::Manual(grid)
        )
        .is_err()
    );
}

#[test]
fn persists_pet_library() {
    use atlas::library::{self, Import, Mode, Settings};
    use std::{fs, process::Command};

    // Изолируем переопределение app_data_dir от остальных тестов.
    const CHILD: &str = "XOPILOT_PET_LIBRARY_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let output =
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "persists_pet_library",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("XOPILOT_DATA_DIR", dir.path())
                .output()
                .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let initial = library::load().unwrap();
    assert_eq!(initial.settings, Settings::default());
    assert!(initial.pets.is_empty());
    let input = tempfile::tempdir().unwrap();
    let image = input.path().join("my-sheet.png");
    let json = input.path().join("sheet.json");
    fs::write(&image, png(32, 48)).unwrap();
    fs::write(&json, manifest().to_string()).unwrap();
    let old =
        library::import(&image, None, Import::Json(&json))
            .unwrap();
    assert_eq!(old.name, "my-sheet");
    assert!(
        library::import(
            &image,
            None,
            Import::Png(atlas::PngLayout::Grid8x11)
        )
        .is_err()
    );
    fs::write(&image, png(1536, 2288)).unwrap();
    let grid_pet = library::import(
        &image,
        None,
        Import::Png(atlas::PngLayout::Grid8x11),
    )
    .unwrap();
    assert_eq!(grid_pet.name, "Новый питомец");
    assert_ne!(grid_pet.id, old.id);
    assert_eq!(
        fs::read(&grid_pet.png_path).unwrap(),
        fs::read(&image).unwrap()
    );
    drop(input);

    let settings = Settings {
        mode: Mode::Visible,
        active_pet: Some(grid_pet.id),
        desktop: true,
        monitor: 1,
    };
    library::save_settings(&settings).unwrap();
    let loaded = library::load().unwrap();
    assert_eq!(loaded.settings, settings);
    assert!(loaded.warnings.is_empty());
    assert_eq!(loaded.pets.len(), 2);
    for original in [&grid_pet, &old] {
        let saved = loaded
            .pets
            .iter()
            .find(|pet| pet.id == original.id)
            .unwrap();
        assert_eq!(saved.name, original.name);
        assert_eq!(saved.layout, original.layout);
    }

    library::rename(grid_pet.id, "  Мой питомец  ")
        .unwrap();
    assert!(library::rename(grid_pet.id, "  ").is_err());
    let renamed = library::load().unwrap();
    let pet = renamed
        .pets
        .iter()
        .find(|pet| pet.id == grid_pet.id)
        .unwrap();
    assert_eq!(pet.name, "Мой питомец");
    assert_eq!(
        renamed.settings.active_pet,
        Some(grid_pet.id)
    );

    fs::write(&old.png_path, b"not a PNG").unwrap();
    assert_eq!(library::load().unwrap().warnings.len(), 1);
    library::remove(grid_pet.id).unwrap();
    library::remove(grid_pet.id).unwrap();
    assert!(!grid_pet.png_path.exists());
    let loaded = library::load().unwrap();
    assert_eq!(
        loaded.settings,
        Settings {
            mode: Mode::Visible,
            active_pet: None,
            ..settings.clone()
        }
    );
    assert!(loaded.pets.is_empty());
    assert!(library::save_settings(&settings).is_err());

    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        let dir = grid_pet.png_path.parent().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir)
            .unwrap();
        assert!(library::remove(grid_pet.id).is_err());
        assert_eq!(
            library::load().unwrap().warnings.len(),
            2
        );
        assert!(outside.path().is_dir());
    }
}
