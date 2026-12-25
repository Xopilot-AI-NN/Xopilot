// Описание: Нативный захват Linux/ALSA в worker без кодеков WebView.
use anyhow::{Context, Result, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

// Keep the formats we negotiate in sync with both typed callbacks.
macro_rules! pcm {
    ($format:expr, $convert:ident, $fallback:expr) => {
        match $format {
            cpal::SampleFormat::I8 => $convert!(i8),
            cpal::SampleFormat::I16 => $convert!(i16),
            cpal::SampleFormat::I24 => $convert!(cpal::I24),
            cpal::SampleFormat::I32 => $convert!(i32),
            cpal::SampleFormat::I64 => $convert!(i64),
            cpal::SampleFormat::U8 => $convert!(u8),
            cpal::SampleFormat::U16 => $convert!(u16),
            cpal::SampleFormat::U24 => $convert!(cpal::U24),
            cpal::SampleFormat::U32 => $convert!(u32),
            cpal::SampleFormat::U64 => $convert!(u64),
            cpal::SampleFormat::F32 => $convert!(f32),
            cpal::SampleFormat::F64 => $convert!(f64),
            _ => $fallback,
        }
    };
}

fn choose_pcm(
    configs: impl IntoIterator<
        Item = cpal::SupportedStreamConfigRange,
    >,
) -> Option<cpal::SupportedStreamConfig> {
    macro_rules! supported {
        ($ty:ty) => {
            true
        };
    }
    configs
        .into_iter()
        .filter(|c| {
            (1..=8).contains(&c.channels())
                && c.min_sample_rate() <= 192000
                && c.max_sample_rate() > 0
                && pcm!(c.sample_format(), supported, false)
        })
        .max_by(|a, b| a.cmp_default_heuristics(b))
        .map(|c| {
            c.try_with_standard_sample_rate()
                .unwrap_or_else(|| {
                    c.with_sample_rate(
                        c.max_sample_rate().min(192000),
                    )
                })
        })
}

/// Смешивает входные каналы с проверкой общего лимита записи.
fn append<T: cpal::Sample>(
    input: &[T],
    channels: usize,
    limit: usize,
    output: &mut Vec<f32>,
) where
    f32: cpal::FromSample<T>,
{
    let available = limit.saturating_sub(output.len());
    output.extend(
        input.chunks_exact(channels).take(available).map(
            |frame| {
                frame
                    .iter()
                    .map(|sample| sample.to_sample::<f32>())
                    .sum::<f32>()
                    / channels as f32
            },
        ),
    );
}

/// Владеет потоком до остановки или 30 секунд. Drop закрывает устройство
/// до подготовки WAV и обращения к модели.
pub(super) fn record(
    stop: CancellationToken,
    automatic: bool,
    progress: Option<super::voice::Progress>,
) -> Result<Vec<u8>> {
    ensure!(!stop.is_cancelled(), "Запись отменена");
    let device = cpal::default_host()
        .default_input_device()
        .context("Микрофон ALSA по умолчанию не найден")?;
    let config = choose_pcm(device.supported_input_configs().map_err(|error|
        anyhow::anyhow!("Микрофон ALSA по умолчанию недоступен: {error}"))?)
        .context("Микрофон ALSA не предлагает совместимый PCM")?;
    let rate = config.sample_rate();
    let channels = usize::from(config.channels());
    let format = config.sample_format();
    let limit = rate as usize * 30;
    let samples =
        Arc::new(Mutex::new(Vec::with_capacity(limit)));
    let target = samples.clone();
    let failure = Arc::new(Mutex::new(None));
    let callback_failure = failure.clone();
    let stream = device.build_input_stream_raw(
        config.config(),
        format,
        move |data, _| {
            let Ok(mut output) = target.lock() else {
                return;
            };
            macro_rules! capture {
                ($ty:ty) => {
                    if let Some(input) = data.as_slice::<$ty>() {
                        append(input, channels, limit, &mut output);
                    }
                };
            }
            pcm!(format, capture, ());
        },
        move |error| {
            if let Ok(mut failure) = callback_failure.lock()
            {
                *failure = Some(error.to_string());
            }
        },
        Some(Duration::from_secs(5)),
    ).map_err(|error| anyhow::anyhow!("Не удалось открыть вход ALSA ({format}, {rate} Гц, {channels} кан.): {error}"))?;
    ensure!(!stop.is_cancelled(), "Запись отменена");
    stream.play().map_err(|error| {
        anyhow::anyhow!(
            "Не удалось запустить микрофон ALSA: {error}"
        )
    })?;
    let began = Instant::now();
    let mut last_input = began;
    let mut gate = super::voice::SilenceGate::default();
    let mut observed = 0;
    let mut start = 0;
    let mut next = rate as usize;

    while !stop.is_cancelled()
        && began.elapsed() < Duration::from_secs(30)
    {
        if failure.lock().unwrap().is_some() {
            break;
        }
        {
            let samples = samples.lock().map_err(|_| {
                anyhow::anyhow!("Ошибка буфера микрофона")
            })?;
            let fresh = &samples[observed..];
            if !fresh.is_empty() {
                last_input = Instant::now();
                observed = samples.len();
                if automatic {
                    let rms = (fresh
                        .iter()
                        .map(|v| v * v)
                        .sum::<f32>()
                        / fresh.len() as f32)
                        .sqrt();
                    let heard = gate.heard;
                    if gate.update(
                        rms,
                        fresh.len() as f32 / rate as f32,
                    ) {
                        break;
                    }
                    if let Some(p) = &progress {
                        if !heard && gate.heard {
                            start = observed
                                .saturating_sub(
                                    rate as usize / 2,
                                );
                            p.heard.cancel();
                        }
                        if gate.heard
                            && observed - start >= next
                        {
                            next += rate as usize * 2;
                            if let Ok(slot) =
                                p.preview.try_reserve()
                            {
                                let segment = samples
                                    [start..]
                                    .to_vec();
                                drop(samples);
                                slot.send(super::voice::encode_wav(&segment, rate));
                            }
                        }
                    }
                }
            }
            if observed >= limit {
                break;
            }
        }
        if last_input.elapsed() >= Duration::from_secs(5) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    if let Some(error) = failure.lock().unwrap().take() {
        anyhow::bail!("Ошибка микрофона ALSA: {error}");
    }
    ensure!(
        last_input.elapsed() < Duration::from_secs(5),
        "Вход ALSA не передаёт аудиоданные. Проверьте системный источник звука"
    );
    let samples = samples.lock().map_err(|_| {
        anyhow::anyhow!("Ошибка буфера микрофона")
    })?;
    ensure!(
        samples.len() >= rate as usize * 15 / 100,
        "Запись слишком короткая"
    );
    // A quiet interval while the other side is speaking isn't an ASR failure.
    // Let record_live renew its bounded capture without submitting silence.
    if progress.is_some() && !gate.heard {
        return Ok(Vec::new());
    }
    let bytes =
        super::media_codecs::wav(&samples[start..], rate);
    super::media::validate_wav(&bytes)?;
    ensure!(
        bytes[44..].iter().any(|&byte| byte != 0),
        "Микрофон передаёт тишину. Проверьте, не выключен ли вход и выбран ли нужный источник"
    );
    ensure!(
        !automatic || gate.heard,
        "Речь не обнаружена. Нажмите Live и попробуйте ещё раз"
    );
    Ok(bytes)
}

/// Интерполирую mono и дублирую отсчёт по выходным каналам без отдельного буфера.
fn fill_output<T: cpal::Sample + cpal::FromSample<f32>>(
    output: &mut [T],
    samples: &[f32],
    start: usize,
    channels: usize,
    ratio: f64,
) -> usize {
    for (offset, frame) in
        output.chunks_mut(channels).enumerate()
    {
        let at = (start + offset) as f64 * ratio;
        let index = at as usize;
        let fraction = (at - index as f64) as f32;
        let left =
            samples.get(index).copied().unwrap_or(0.);
        let right =
            samples.get(index + 1).copied().unwrap_or(0.);
        let value = left + (right - left) * fraction;
        frame.fill(T::from_sample_(value.clamp(-1., 1.)));
    }
    output.len() / channels
}

/// Вывожу PCM через ALSA, поток закрывается сразу после отмены или конца фразы.
pub(super) fn play(
    samples: Vec<f32>,
    rate: u32,
    stop: CancellationToken,
) -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    ensure!(!samples.is_empty() && rate > 0, "Пустой звук");
    let device = cpal::default_host()
        .default_output_device()
        .context("Устройство вывода звука не найдено")?;
    let config = device.default_output_config()?;
    let format = config.sample_format();
    ensure!(
        matches!(
            format,
            cpal::SampleFormat::F32
                | cpal::SampleFormat::F64
                | cpal::SampleFormat::I16
                | cpal::SampleFormat::U16
                | cpal::SampleFormat::I32
        ),
        "Неподдерживаемый формат вывода звука"
    );
    let output_rate = config.sample_rate();
    let channels = usize::from(config.channels());
    ensure!(
        output_rate > 0 && channels > 0,
        "Неверные параметры вывода звука"
    );
    let frames = (samples.len() as u64
        * u64::from(output_rate)
        / u64::from(rate)) as usize;
    let cursor = Arc::new(AtomicUsize::new(0));
    let position = cursor.clone();
    let failure = Arc::new(Mutex::new(None));
    let callback_failure = failure.clone();
    let ratio = f64::from(rate) / f64::from(output_rate);
    let stream = device.build_output_stream_raw(
        config.config(),
        format,
        move |data, _| {
            let start = position.load(Ordering::Relaxed);
            let frames = match format {
                cpal::SampleFormat::F32 => data
                    .as_slice_mut::<f32>()
                    .map(|output| {
                        fill_output(
                            output, &samples, start,
                            channels, ratio,
                        )
                    })
                    .unwrap_or(0),
                cpal::SampleFormat::F64 => data
                    .as_slice_mut::<f64>()
                    .map(|output| {
                        fill_output(
                            output, &samples, start,
                            channels, ratio,
                        )
                    })
                    .unwrap_or(0),
                cpal::SampleFormat::I16 => data
                    .as_slice_mut::<i16>()
                    .map(|output| {
                        fill_output(
                            output, &samples, start,
                            channels, ratio,
                        )
                    })
                    .unwrap_or(0),
                cpal::SampleFormat::U16 => data
                    .as_slice_mut::<u16>()
                    .map(|output| {
                        fill_output(
                            output, &samples, start,
                            channels, ratio,
                        )
                    })
                    .unwrap_or(0),
                cpal::SampleFormat::I32 => data
                    .as_slice_mut::<i32>()
                    .map(|output| {
                        fill_output(
                            output, &samples, start,
                            channels, ratio,
                        )
                    })
                    .unwrap_or(0),
                _ => 0,
            };
            position.fetch_add(frames, Ordering::Relaxed);
        },
        move |error| {
            if let Ok(mut value) = callback_failure.lock() {
                *value = Some(error.to_string());
            }
        },
        Some(Duration::from_secs(5)),
    )?;
    stream.play()?;
    let began = Instant::now();
    while !stop.is_cancelled()
        && cursor.load(Ordering::Relaxed) < frames
    {
        if failure.lock().unwrap().is_some() {
            break;
        }
        ensure!(
            began.elapsed().as_secs_f64()
                < frames as f64 / f64::from(output_rate)
                    + 5.,
            "Устройство звука не отвечает"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    if !stop.is_cancelled() {
        std::thread::sleep(Duration::from_millis(120));
    }
    drop(stream);
    if let Some(error) = failure.lock().unwrap().take() {
        anyhow::bail!("Ошибка звука: {error}");
    }
    ensure!(
        !stop.is_cancelled(),
        "Озвучивание остановлено"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Проверяю дублирование каналов, промежуточный отсчёт и тишину после конца.
    #[test]
    fn output_interpolates_mono_and_fills_end_with_silence()
    {
        let mut output = [0f32; 8];
        assert_eq!(
            super::fill_output(
                &mut output,
                &[1., 0.],
                0,
                2,
                0.5
            ),
            4
        );
        assert_eq!(
            output,
            [1., 1., 0.5, 0.5, 0., 0., 0., 0.]
        );
        let mut integer = [0i16; 2];
        super::fill_output(
            &mut integer,
            &[-2., 2.],
            0,
            1,
            1.,
        );
        assert_eq!(integer, [i16::MIN, i16::MAX]);
    }

    use super::*;
    #[test]
    fn input_is_downmixed_and_bounded() {
        let mut output = Vec::new();
        append(
            &[0.5_f32, -0.5, 0.2, 0.4, 1.0, 1.0],
            2,
            2,
            &mut output,
        );
        assert_eq!(output.len(), 2);
        assert_eq!(output[0], 0.0);
        assert!((output[1] - 0.3).abs() < 0.001);
        append(&[i16::MAX, i16::MAX], 2, 2, &mut output);
        assert_eq!(output.len(), 2);
    }
}
