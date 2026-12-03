// Узкая полоса WebView получает свайп меню раньше системного «Назад».
use dioxus::mobile::wry::JniHandle;

#[derive(serde::Deserialize)]
pub(super) struct Edge {
    top: i32,
    bottom: i32,
    width: i32,
}

/// Применяет прямоугольник в физических пикселях на UI-потоке Android.
pub(super) fn set_edge(
    handle: JniHandle,
    edge: Option<Edge>,
) {
    handle.exec(move |env, _, webview| {
        if webview.is_null() {
            return;
        }
        let result: anyhow::Result<()> = env.with_local_frame(12, |env| {
            let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
            if sdk < 29 {
                return Ok(());
            }
            let list = env.new_object("java/util/ArrayList", "()V", &[])?;
            if let Some(edge) = edge {
                let width = env.call_method(webview, "getWidth", "()I", &[])?.i()?;
                let height = env.call_method(webview, "getHeight", "()I", &[])?.i()?;
                let right = edge.width.min(width);
                let top = edge.top.max(0);
                let bottom = edge.bottom.min(height);
                if right > 0 && bottom > top {
                    let rect = env.new_object(
                        "android/graphics/Rect", "(IIII)V",
                        &[0.into(), top.into(), right.into(), bottom.into()],
                    )?;
                    env.call_method(&list, "add", "(Ljava/lang/Object;)Z", &[(&rect).into()])?;
                }
            }
            env.call_method(
                webview, "setSystemGestureExclusionRects", "(Ljava/util/List;)V", &[(&list).into()],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            tracing::debug!(%error, "Не удалось обновить полосу свайпа Android");
        }
    });
}

/// Закрывает системную клавиатуру при открытии меню. Состояние черновика остаётся в Rust.
pub(in crate::app) fn hide_keyboard(handle: JniHandle) {
    handle.exec(|env, activity, webview| {
        if webview.is_null() {
            return;
        }
        let result: anyhow::Result<()> = env.with_local_frame(12, |env| {
            let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
            if sdk >= 30 {
                let controller = env.call_method(
                    webview, "getWindowInsetsController", "()Landroid/view/WindowInsetsController;", &[],
                )?.l()?;
                if !controller.is_null() {
                    let ime = env.call_static_method("android/view/WindowInsets$Type", "ime", "()I", &[])?.i()?;
                    env.call_method(&controller, "hide", "(I)V", &[ime.into()])?;
                    return Ok(());
                }
            }

            let token = env.call_method(webview, "getWindowToken", "()Landroid/os/IBinder;", &[])?.l()?;
            if !token.is_null() {
                let service = env.new_string("input_method")?;
                let manager = env.call_method(
                    activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&service).into()],
                )?.l()?;
                if !manager.is_null() {
                    env.call_method(
                        &manager, "hideSoftInputFromWindow", "(Landroid/os/IBinder;I)Z", &[(&token).into(), 0.into()],
                    )?;
                }
            }
            Ok(())
        });
        if let Err(error) = result {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            tracing::debug!(%error, "Не удалось скрыть клавиатуру Android");
        }
    });
}
