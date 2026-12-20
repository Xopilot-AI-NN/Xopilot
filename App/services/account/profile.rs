// Описание: Профиль и память. Не теряем поля, записанные предыдущей версией.
use super::db::{Store, read_json, write_json};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// Создаёт постоянный профиль первого запуска, сохраняя прежнее имя, фото и память.
pub fn ensure_local(store: &Store) -> Result<()> {
    store.with(|db| {
        let mut value: Value = read_json(db, "profile_v1")?;
        let original = value.clone();
        if !value.is_object() {
            value = json!({"name": db.get_setting("profile_name")?.unwrap_or_else(|| "Пользователь".into()), "avatar": ""});
        }
        if value["id"].as_str().is_none() { value["id"] = uuid::Uuid::new_v4().to_string().into(); }
        if value.get("created_at").is_none() { value["created_at"] = json!(super::canvases::now()); }
        // Уже созданный профиль не вызывает fsync при каждом возвращении в приложение.
        super::user_memory::normalize_legacy(&mut value);
        if value != original { write_json(db, "profile_v1", &value)?; }
        // Один раз заменяем прежний ручной выбор новой автоматической политикой.
        if db.get_setting("compute_policy_v1")?.is_none() {
            db.set_setting("llm_backend", "auto")?;
            db.set_setting("compute_policy_v1", "1")?;
        }
        Ok(())
    })
}

/// Читает сохранённое значение без изменения неизвестных полей.
pub fn read(store: &Store) -> Result<Value> {
    store.with(|db| {
        let value: Value = read_json(db, "profile_v1")?;
        Ok(if value.is_object() { value } else { json!({"name": db.get_setting("profile_name")?.unwrap_or_else(|| "Пользователь".into()), "avatar": ""}) })
    })
}

/// Обновляет существующую запись с сохранением её идентичности.
pub fn update(
    store: &Store,
    name: &str,
    memory: &str,
) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && name.chars().count() <= 50
            && !name.chars().any(char::is_control),
        "Введите имя от 1 до 50 символов"
    );
    store.with(|db| {
        let mut value: Value = read_json(db, "profile_v1")?;
        if !value.is_object() {
            value = json!({"avatar": ""});
        }
        value["name"] = name.trim().into();
        // Отдельный ключ для свободных инструкций не перезаписывает структурированную память.
        db.set_setting("personal_instructions", memory)?;
        db.set_setting("profile_name", name.trim())?;
        write_json(db, "profile_v1", &value)
    })
}
/// Сохраняет инструкции, не затрагивая имя и остальные настройки профиля.
pub fn save_personal_instructions(
    store: &Store,
    instructions: &str,
) -> Result<()> {
    store.with(|db| {
        Ok(db.set_setting(
            "personal_instructions",
            instructions,
        )?)
    })
}

/// Проверяет имя и обновляет его без изменения памяти пользователя.
pub fn rename(store: &Store, name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && name.chars().count() <= 50
            && !name.chars().any(char::is_control),
        "Введите имя от 1 до 50 символов"
    );
    store.with(|db| {
        let mut value: Value = read_json(db, "profile_v1")?;
        if !value.is_object() {
            value = json!({"avatar":""});
        }
        value["name"] = name.trim().into();
        db.set_setting("profile_name", name.trim())?;
        write_json(db, "profile_v1", &value)
    })
}
/// Ограничивает декодирование изображения, обрезает до 256×256 и сохраняет в SQLCipher.
pub fn avatar(
    store: &Store,
    bytes: &[u8],
) -> Result<String> {
    use base64::Engine as _;
    ensure!(
        bytes.len() <= 8 * 1024 * 1024,
        "Изображение больше 8 МиБ"
    );
    let mut reader = image::ImageReader::new(
        std::io::Cursor::new(bytes),
    )
    .with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode()?.resize_to_fill(
        256,
        256,
        image::imageops::FilterType::Triangle,
    );
    let mut result = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut result, image::ImageFormat::Png)?;
    let encoded = base64::prelude::BASE64_STANDARD
        .encode(result.into_inner());
    store.with(|db|{let mut value=read_json::<Value>(db,"profile_v1")?;if !value.is_object(){value=json!({"name":db.get_setting("profile_name")?.unwrap_or_else(||"Пользователь".into())});}value["avatar"]=encoded.clone().into();write_json(db,"profile_v1",&value)})?;
    Ok(encoded)
}
/// Читает выбранное изображение с ограничением 8 МиБ и передаёт нормализатору.
pub fn avatar_file(
    store: &Store,
    path: &std::path::Path,
) -> Result<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    avatar(store, &bytes)
}

fn clean_text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| {
        !text.is_empty()
            && !text.chars().any(char::is_control)
    })
}

pub(crate) fn utc_datetime_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    let (year, month, day) = utc_date_parts(days);
    format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}"
    )
}

pub(super) fn utc_date_parts(days: i64) -> (i64, u64, u64) {
    // Алгоритм Ховарда Хиннанта (civil_from_days) для форматирования YYYY-MM-DD без внешних крейтов.
    let z = days + 719_468;
    let era =
        if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524
        - doe / 146_096)
        / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

pub(crate) fn local_datetime_string() -> String {
    #[cfg(unix)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as libc::time_t)
            .unwrap_or(0);
        let mut tm: libc::tm =
            unsafe { std::mem::zeroed() };
        let ok = unsafe {
            !libc::localtime_r(&secs, &mut tm).is_null()
        };
        if ok {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec,
            );
        }
    }
    utc_datetime_string()
}

/// Собирает язык ответа, имя аккаунта, базовые сведения о сеансе и память пользователя.
pub fn instructions(store: &Store) -> Result<String> {
    instructions_for_workspace(store, "")
}

pub(crate) fn instructions_for_workspace(
    store: &Store,
    workspace_id: &str,
) -> Result<String> {
    instructions_with_memory(store, workspace_id)
        .map(|(instructions, _)| instructions)
}

pub(crate) fn instructions_with_memory(
    store: &Store,
    workspace_id: &str,
) -> Result<(String, bool)> {
    let profile = read(store)?;
    let cloud = super::cloud_account::state(store)?;
    let saved_memory =
        super::user_memory::context_for_workspace(
            store,
            workspace_id,
        )?;
    store.with(|db| {
        let personal = db
            .get_setting("personal_instructions")?
            .unwrap_or_default();
        let english =
            db.get_setting("response_language")?.as_deref()
                == Some("en");
        let language = if english {
            "Reply in English."
        } else {
            "Отвечай по-русски."
        };

        let local_name =
            clean_text(profile["name"].as_str())
                .filter(|name| *name != "Пользователь");
        let cloud_display =
            cloud.as_ref().and_then(|acc| {
                clean_text(acc["display_name"].as_str())
            });
        let cloud_username =
            cloud.as_ref().and_then(|acc| {
                clean_text(acc["username"].as_str())
            });
        let cloud_email = cloud.as_ref().and_then(|acc| {
            clean_text(acc["email"].as_str())
        });
        let cloud_subscription =
            cloud.as_ref().and_then(|acc| {
                clean_text(acc["subscription"].as_str())
            });
        let cloud_device = cloud.as_ref().and_then(|acc| {
            clean_text(acc["device_name"].as_str())
        });

        let primary_name = local_name
            .or(cloud_display)
            .or(cloud_username)
            .unwrap_or("Пользователь");

        let mut details = vec![if english {
            format!("- User: {primary_name}")
        } else {
            format!("- Пользователь: {primary_name}")
        }];
        if let Some(display) = cloud_display
            && display != primary_name
        {
            details.push(if english {
                format!("- Account display name: {display}")
            } else {
                format!("- Имя в аккаунте: {display}")
            });
        }
        if let Some(username) = cloud_username {
            details.push(if english {
                format!("- Account handle: @{username}")
            } else {
                format!("- Никнейм аккаунта: @{username}")
            });
        }
        if let Some(email) = cloud_email {
            details.push(if english {
                format!("- Account email: {email}")
            } else {
                format!("- Email аккаунта: {email}")
            });
        }
        if let Some(subscription) = cloud_subscription {
            details.push(if english {
                format!("- Subscription: {subscription}")
            } else {
                format!("- Подписка: {subscription}")
            });
        } else if cloud.is_some() {
            details.push(if english {
                "- Account type: cloud".into()
            } else {
                "- Тип профиля: облачный аккаунт".into()
            });
        }
        if let Some(device) = cloud_device {
            details.push(if english {
                format!(
                    "- Device: {device} ({})",
                    std::env::consts::OS
                )
            } else {
                format!(
                    "- Устройство: {device} ({})",
                    std::env::consts::OS
                )
            });
        } else {
            details.push(if english {
                format!(
                    "- Platform: {}",
                    std::env::consts::OS
                )
            } else {
                format!(
                    "- Платформа: {}",
                    std::env::consts::OS
                )
            });
        }
        // A per-second clock invalidates the shared prompt prefix every turn.
        // Exact local time is available through now_local() in run_code.
        let now = local_datetime_string();
        let date = now
            .split_once(' ')
            .map_or(now.as_str(), |(date, _)| date);
        details.push(if english {
            format!("- Local date: {date}")
        } else {
            format!("- Местная дата: {date}")
        });

        let mut sections = vec![
            language.to_owned(),
            if english {
                format!(
                    "User and session info:\n{}",
                    details.join("\n")
                )
            } else {
                format!(
                    "Сведения о пользователе и сеансе:\n{}",
                    details.join("\n")
                )
            },
        ];
        if !personal.trim().is_empty() {
            sections.push(if english {
                format!(
                    "Personal instructions:\n{}",
                    personal.trim()
                )
            } else {
                format!(
                    "Личные инструкции пользователя:\n{}",
                    personal.trim()
                )
            });
        }
        if !saved_memory.trim().is_empty() {
            sections.push(if english {
                format!(
                    "Saved user memory:\n{}",
                    saved_memory.trim()
                )
            } else {
                format!(
                    "Сохранённая память пользователя:\n{}",
                    saved_memory.trim()
                )
            });
        }
        Ok((
            sections.join("\n\n"),
            !saved_memory.trim().is_empty()
                || primary_name != "Пользователь",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_include_cloud_account_details_without_secrets()
     {
        let dir = tempfile::tempdir().unwrap();
        let db = advanced_xopilot::db::Database::open(
            dir.path().join("xopilot.db"),
            &"00".repeat(32),
        )
        .unwrap();
        let store = Store::new(db);
        ensure_local(&store).unwrap();
        store
            .write(
                super::super::cloud_account::KEY,
                &json!({
                    "access_token": "secret-jwt-token",
                    "refresh_token": "secret-refresh-token",
                    "username": "DenBroLiik",
                    "display_name": "Денис",
                    "email": "den@example.com",
                    "subscription": "Zephyr Plus",
                    "device_name": "Arch-Laptop"
                }),
            )
            .unwrap();

        let text =
            instructions_for_workspace(&store, "").unwrap();
        assert!(text.contains("Пользователь: Денис"));
        assert!(!text.contains("Твоё имя"));
        assert!(text.lines().any(|line| {
            line.strip_prefix("- Местная дата: ")
                .is_some_and(|date| date.len() == 10)
        }));
        assert!(
            text.contains("Никнейм аккаунта: @DenBroLiik")
        );
        assert!(
            text.contains(
                "Email аккаунта: den@example.com"
            )
        );
        assert!(text.contains("Подписка: Zephyr Plus"));
        assert!(text.contains("Устройство: Arch-Laptop"));
        assert!(!text.contains("secret-jwt-token"));
        assert!(!text.contains("secret-refresh-token"));
    }
}
