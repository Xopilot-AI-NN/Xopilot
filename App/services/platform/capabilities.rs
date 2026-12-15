// Описание: Единые платформенные интерфейсы и карта возможностей (Linux, Windows, Android).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    Linux,
    Windows,
    Android,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportStatus {
    Supported,
    Unsupported(&'static str),
}

impl SupportStatus {
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Supported => None,
            Self::Unsupported(reason) => Some(reason),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub platform: PlatformKind,
    pub workspace_filesystem: SupportStatus,
    pub workspace_watch: SupportStatus,
    pub external_editor: SupportStatus,
    pub audio_capture: SupportStatus,
    pub audio_playback: SupportStatus,
    pub web_preview: SupportStatus,
    pub workspace_sandbox: SupportStatus,
    pub local_code_execution: SupportStatus,
    pub computer_control: SupportStatus,
}

pub const fn current_platform() -> PlatformKind {
    #[cfg(target_os = "linux")]
    {
        PlatformKind::Linux
    }
    #[cfg(target_os = "windows")]
    {
        PlatformKind::Windows
    }
    #[cfg(target_os = "android")]
    {
        PlatformKind::Android
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "android"
    )))]
    {
        PlatformKind::Other
    }
}

pub fn capabilities() -> PlatformCapabilities {
    match current_platform() {
        PlatformKind::Linux => PlatformCapabilities {
            platform: PlatformKind::Linux,
            workspace_filesystem: SupportStatus::Supported,
            workspace_watch: SupportStatus::Supported,
            external_editor: SupportStatus::Supported,
            audio_capture: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Аудиозахват доступен в desktop-сборке.",
                )
            },
            audio_playback: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Воспроизведение звука доступно в desktop-сборке.",
                )
            },
            web_preview: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Предпросмотр WebKitGTK доступен в desktop-сборке.",
                )
            },
            workspace_sandbox: SupportStatus::Supported,
            local_code_execution: SupportStatus::Supported,
            computer_control: if cfg!(all(
                target_os = "linux",
                feature = "desktop"
            )) {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Управление ПК доступно только в desktop-сборке Linux.",
                )
            },
        },
        PlatformKind::Windows => PlatformCapabilities {
            platform: PlatformKind::Windows,
            workspace_filesystem: SupportStatus::Supported,
            workspace_watch: SupportStatus::Unsupported(
                "Наблюдение за изменениями каталога на Windows будет подключено на следующем этапе.",
            ),
            external_editor: SupportStatus::Unsupported(
                "Запуск внешнего редактора на Windows будет подключён на следующем этапе.",
            ),
            audio_capture: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Аудиозахват WASAPI доступен в desktop-сборке.",
                )
            },
            audio_playback: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Воспроизведение WASAPI доступно в desktop-сборке.",
                )
            },
            web_preview: if cfg!(feature = "desktop") {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported(
                    "Предпросмотр WebView2 доступен в desktop-сборке.",
                )
            },
            workspace_sandbox: SupportStatus::Unsupported(
                "Изолированная среда запуска Windows (AppContainer) будет подключена на этапе 9.",
            ),
            local_code_execution:
                SupportStatus::Unsupported(
                    "Изолированное выполнение кода на Windows (AppContainer) будет подключено на этапе 9.",
                ),
            computer_control: SupportStatus::Unsupported(
                "Управление ПК на Windows будет подключено на этапе 9 вместе с AppContainer.",
            ),
        },
        PlatformKind::Android => PlatformCapabilities {
            platform: PlatformKind::Android,
            workspace_filesystem: SupportStatus::Supported,
            workspace_watch: SupportStatus::Unsupported(
                "Отслеживание изменений каталога недоступно для Android SAF.",
            ),
            external_editor: SupportStatus::Unsupported(
                "Запуск внешнего настольного редактора недоступен на Android.",
            ),
            audio_capture: SupportStatus::Supported,
            audio_playback: SupportStatus::Supported,
            web_preview: SupportStatus::Supported,
            workspace_sandbox: SupportStatus::Unsupported(
                "Локальное выполнение произвольного кода и терминала недоступно в песочнице Android OS.",
            ),
            local_code_execution:
                SupportStatus::Unsupported(
                    "Локальное выполнение произвольного кода и терминала недоступно в песочнице Android OS.",
                ),
            computer_control: SupportStatus::Unsupported(
                "Управление локальным компьютером недоступно на Android.",
            ),
        },
        PlatformKind::Other => PlatformCapabilities {
            platform: PlatformKind::Other,
            workspace_filesystem:
                SupportStatus::Unsupported(
                    "Платформа не поддерживается.",
                ),
            workspace_watch: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            external_editor: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            audio_capture: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            audio_playback: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            web_preview: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            workspace_sandbox: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
            local_code_execution:
                SupportStatus::Unsupported(
                    "Платформа не поддерживается.",
                ),
            computer_control: SupportStatus::Unsupported(
                "Платформа не поддерживается.",
            ),
        },
    }
}

pub trait WorkspaceWatchBackend {
    fn watch_status() -> SupportStatus;
}

pub trait ExternalEditorBackend {
    fn editor_status() -> SupportStatus;
}

pub trait AudioBackend {
    fn audio_status() -> SupportStatus;
}

pub trait WebPreviewBackend {
    fn preview_status() -> SupportStatus;
    fn engine_name() -> &'static str;
}

pub trait SandboxBackend {
    fn sandbox_status() -> SupportStatus;
    fn backend_name() -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_current_platform() {
        let caps = capabilities();
        assert_eq!(caps.platform, current_platform());
        #[cfg(target_os = "linux")]
        {
            assert_eq!(caps.platform, PlatformKind::Linux);
            assert!(
                caps.workspace_filesystem.is_supported()
            );
            assert!(caps.workspace_sandbox.is_supported());
            assert!(
                caps.local_code_execution.is_supported()
            );
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(
                caps.platform,
                PlatformKind::Windows
            );
            assert!(
                caps.workspace_filesystem.is_supported()
            );
        }
        #[cfg(target_os = "android")]
        {
            assert_eq!(
                caps.platform,
                PlatformKind::Android
            );
            assert!(
                caps.workspace_filesystem.is_supported()
            );
            assert!(!caps.workspace_sandbox.is_supported());
            assert!(
                !caps.local_code_execution.is_supported()
            );
        }
    }
}
