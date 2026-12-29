// Описание: Управление паузой, очередью уточнений и метриками выполнения агента.
use crate::services::generation;
use anyhow::{Result, bail, ensure};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Control {
    pause: watch::Sender<bool>,
    pub(super) inbox: Arc<Mutex<Inbox>>,
    pub(super) model_step_ids:
        Arc<std::sync::atomic::AtomicUsize>,
    /// Число запусков команды: их действия не должны делить ID в журнале.
    pub(in crate::services) delegations:
        Arc<std::sync::atomic::AtomicUsize>,
    pub(super) metrics:
        Option<generation::metrics::Accumulator>,
    /// Токены специалистов команды: интерфейс может остановить одного,
    /// не обрывая остальных и координатора.
    specialists: Arc<
        Mutex<
            std::collections::HashMap<
                usize,
                CancellationToken,
            >,
        >,
    >,
}
impl Default for Control {
    /// Задаёт исходное состояние без запущенных действий.
    fn default() -> Self {
        Self {
            pause: watch::channel(false).0,
            inbox: Default::default(),
            model_step_ids: Default::default(),
            delegations: Default::default(),
            metrics: None,
            specialists: Default::default(),
        }
    }
}
impl Control {
    pub(crate) fn measured(
        metrics: generation::metrics::Accumulator,
    ) -> Self {
        Self {
            metrics: Some(metrics),
            ..Self::default()
        }
    }

    /// Возвращает текущий флаг паузы задачи.
    pub fn paused(&self) -> bool {
        *self.pause.borrow()
    }
    /// Будит ожидающие шаги при изменении состояния паузы.
    pub fn set_paused(&self, paused: bool) {
        self.pause.send_replace(paused);
    }
    /// Ожидает снятия паузы, сохраняя возможность отмены.
    pub(in crate::services) async fn checkpoint(
        &self,
        token: &CancellationToken,
    ) -> Result<()> {
        let mut pause = self.pause.subscribe();
        loop {
            ensure!(
                !token.is_cancelled(),
                "Задача остановлена"
            );
            if !*pause.borrow_and_update() {
                return Ok(());
            }
            tokio::select! {_=token.cancelled()=>bail!("Задача остановлена"),changed=pause.changed()=>{changed?;}}
        }
    }
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) closed: bool,
    pub(super) notes: Vec<Note>,
}

pub(super) struct Note {
    pub(super) id: Option<i64>,
    pub(super) text: String,
}

/// Закрываю приём уточнений при любом выходе, включая ошибку модели и отмену.
pub struct ControlLifetime(Control);
impl Drop for ControlLifetime {
    fn drop(&mut self) {
        if let Ok(mut inbox) = self.0.inbox.lock() {
            inbox.closed = true;
        }
    }
}
impl Control {
    /// Принимаю уточнение без обрыва выполняющегося инструмента.
    pub fn submit(&self, text: &str) -> Result<()> {
        self.push_note(None, text)
    }

    pub(crate) fn submit_saved(
        &self,
        id: i64,
        text: &str,
    ) -> Result<()> {
        self.push_note(Some(id), text)
    }

    fn push_note(
        &self,
        id: Option<i64>,
        text: &str,
    ) -> Result<()> {
        ensure!(
            !text.trim().is_empty(),
            "Напишите уточнение"
        );
        ensure!(
            text.chars().count() <= 8000,
            "Уточнение длиннее 8000 символов"
        );
        let mut inbox =
            self.inbox.lock().map_err(|_| {
                anyhow::anyhow!("Ошибка очереди уточнений")
            })?;
        ensure!(
            !inbox.closed,
            "Задача уже завершилась. Отправьте сообщение обычным способом"
        );
        ensure!(
            inbox.notes.len() < 20,
            "В задаче уже 20 ожидающих уточнений"
        );
        inbox.notes.push(Note {
            id,
            text: text.to_owned(),
        });
        Ok(())
    }
    /// Исследователи разделяют паузу, но не забирают уточнения координатора и не управляют его командой.
    pub(in crate::services) fn fork(&self) -> Self {
        Self {
            pause: self.pause.clone(),
            inbox: Default::default(),
            model_step_ids: self.model_step_ids.clone(),
            delegations: self.delegations.clone(),
            metrics: self.metrics.clone(),
            specialists: Default::default(),
        }
    }
    /// Возвращаю непринятые шагом сообщения для восстановления черновика.
    pub(in crate::services) fn pending_notes(
        &self,
    ) -> Vec<String> {
        self.inbox
            .lock()
            .map(|i| {
                i.notes
                    .iter()
                    .map(|note| note.text.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Регистрирую токен специалиста, чтобы интерфейс мог остановить его отдельно.
    pub(in crate::services) fn register_specialist(
        &self,
        index: usize,
        token: CancellationToken,
    ) {
        if let Ok(mut registry) = self.specialists.lock() {
            registry.insert(index, token);
        }
    }
    pub(in crate::services) fn unregister_specialist(
        &self,
        index: usize,
    ) {
        if let Ok(mut registry) = self.specialists.lock() {
            registry.remove(&index);
        }
    }
    /// Останавливаю отдельного специалиста; координатор и остальные продолжают.
    pub fn cancel_specialist(&self, index: usize) -> bool {
        self.specialists
            .lock()
            .ok()
            .and_then(|mut registry| {
                registry
                    .remove(&index)
                    .map(|token| token.cancel())
            })
            .is_some()
    }
    /// Останавливаю всех зарегистрированных специалистов команды.
    pub fn cancel_team(&self) -> usize {
        match self.specialists.lock() {
            Ok(mut registry) => {
                let count = registry.len();
                for (_, token) in registry.drain() {
                    token.cancel();
                }
                count
            }
            Err(_) => 0,
        }
    }
    pub fn take_pending(&self) -> Vec<String> {
        self.inbox
            .lock()
            .map(|mut i| {
                i.notes
                    .drain(..)
                    .map(|note| note.text)
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Один guard относится ко всей задаче, включая подготовку команды.
    pub fn close_on_drop(&self) -> ControlLifetime {
        ControlLifetime(self.clone())
    }
}
