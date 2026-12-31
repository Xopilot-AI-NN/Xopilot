use anyhow::{Result, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read};

pub const KEY: &str = "custom_background_v1";
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct Background {
    pub image: String,
    pub enabled: bool,
    pub dim: u8,
    pub blur: u8,
    pub brightness: u8,
    pub saturation: u8,
    pub fit: String,
    pub position: String,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            image: String::new(),
            enabled: false,
            dim: 35,
            blur: 0,
            brightness: 100,
            saturation: 100,
            fit: "cover".into(),
            position: "center".into(),
        }
    }
}

impl Background {
    pub fn active(&self) -> bool {
        self.enabled && !self.image.is_empty()
    }
    pub fn source(&self) -> String {
        format!("data:image/jpeg;base64,{}", self.image)
    }
    pub fn fit_mode(&self) -> &'static str {
        match self.fit.as_str() {
            "contain" => "contain",
            "fill" => "fill",
            _ => "cover",
        }
    }
    pub fn position_mode(&self) -> &'static str {
        match self.position.as_str() {
            "top" => "center top",
            "bottom" => "center bottom",
            _ => "center center",
        }
    }
    pub fn filter_css(&self) -> Option<String> {
        let blur = self.blur.min(24);
        let brightness = self.brightness.clamp(50, 150);
        let saturation = self.saturation.clamp(0, 200);
        let mut parts = Vec::new();
        if blur > 0 {
            parts.push(format!("blur({blur}px)"));
        }
        if brightness != 100 {
            parts.push(format!(
                "brightness({:.2})",
                f32::from(brightness) / 100.0
            ));
        }
        if saturation != 100 {
            parts.push(format!(
                "saturate({:.2})",
                f32::from(saturation) / 100.0
            ));
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

pub fn normalize(bytes: &[u8]) -> Result<String> {
    ensure!(
        bytes.len() <= MAX_BYTES,
        "Изображение больше 16 МиБ"
    );
    let mut reader =
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(
                image::ImageFormat::Jpeg
                    | image::ImageFormat::Png
                    | image::ImageFormat::WebP
            )
        ),
        "Поддерживаются JPEG, PNG и WebP"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader
        .decode()?
        .resize(
            2560,
            2560,
            image::imageops::FilterType::Triangle,
        )
        .to_rgb8();
    let mut output = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut output,
        85,
    )
    .encode_image(&picture)?;
    Ok(BASE64_STANDARD.encode(output))
}

pub fn from_file(path: &std::path::Path) -> Result<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    normalize(&bytes)
}

#[component]
pub fn BackgroundLayer() -> Element {
    let state = use_context::<
        Signal<crate::app::state::AppState>,
    >();
    let background =
        use_memo(move || state.read().background.clone());
    let value = background.read();
    rsx! {
        if value.active() {
            div { class: "custom-background-layer", "aria-hidden": "true",
                img {
                    src: value.source(),
                    alt: "",
                    style: {
                        let opacity = 1.0 - f32::from(value.dim.min(100)) / 100.0;
                        let fit = value.fit_mode();
                        let pos = value.position_mode();
                        if let Some(filter) = value.filter_css() {
                            format!("object-fit:{fit};object-position:{pos};filter:{filter};opacity:{opacity};transform:translate3d(0,0,0)")
                        } else {
                            format!("object-fit:{fit};object-position:{pos};opacity:{opacity};transform:translate3d(0,0,0)")
                        }
                    },
                }
            }
        }
    }
}

use dioxus::prelude::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_and_oversized_images() {
        assert!(normalize(b"not an image").is_err());
        assert!(
            normalize(&vec![0; MAX_BYTES + 1]).is_err()
        );
    }
    #[test]
    fn normalizes_png_to_jpeg() {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(32, 16)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let encoded = normalize(bytes.get_ref()).unwrap();
        let decoded =
            BASE64_STANDARD.decode(encoded).unwrap();
        assert_eq!(
            image::guess_format(&decoded).unwrap(),
            image::ImageFormat::Jpeg
        );
    }
}
