// Файл: Services/src/db/mod.rs
// Модуль локальной БД (SQLCipher-шифрование, WAL).
// Хранит настройки программы, чаты и сообщения (с цитатами/ответами/вложениями).
//
// СХЕМА ВЕРСИОНИРУЕТСЯ через SQLite `PRAGMA user_version`.
// Каждое изменение архитектуры/новые настройки в будущем — это новая `if version < N { ... }`
// ветка в `migrate()`, никогда не переделывать уже выпущенные шаги — это гарантирует,
// что БД пользователя, созданная на старой версии приложения, безопасно доедет до актуальной,
// без потери данных.
//
// ВАЖНО: синхронизация между устройствами (local_changes/sync_records и т.п.) живёт отдельно от
// этого файла и управляется своим кодом/миграциями — не дублировать здесь uuid/tombstones/updated_at
// на chats/messages, пока это явно не согласовано с тем, что уже есть в реальной БД (user_version там выше,
// чем CURRENT_SCHEMA_VERSION ниже, и migrate() корректно ничего не трогает в этом случае).

use rusqlite::{
    Connection, OptionalExtension, Result, params,
};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Текущая версия схемы. Повышать при каждом изменении схемы и добавлять ветку в migrate().
const CURRENT_SCHEMA_VERSION: i32 = 4;

/// Одно сообщение со всеми полями: цитата/ответ — произвольный текст (не ссылка на другое сообщение по id),
/// вложения — список (имя_файла, путь_к_файлу).
#[derive(
    Debug,
    Clone,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct StoredMessage {
    #[serde(default, skip_serializing)]
    pub id: i64,
    pub role: String,
    pub content: String,
    pub quote: Option<String>,
    pub reply_to: Option<String>,
    pub attachments: Vec<(String, String)>,
    pub created_at: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub elapsed_seconds: Option<f64>,
}

impl StoredMessage {
    /// Префикс отличает ссылку от старых ответов, где поле могло содержать любой текст.
    pub fn reply_reference(id: i64) -> String {
        format!("message:{id}")
    }

    pub fn reply_to_id(&self) -> Option<i64> {
        Self::parse_reply_reference(
            self.reply_to.as_deref()?,
        )
    }

    fn parse_reply_reference(
        reference: &str,
    ) -> Option<i64> {
        reference.strip_prefix("message:")?.parse().ok()
    }

    pub fn reply_original<'a>(
        &self,
        history: &'a [Self],
    ) -> Option<&'a Self> {
        let id = self.reply_to_id()?;
        history.iter().find(|message| message.id == id)
    }
}

pub struct Database {
    conn: Connection,
}

impl Database {
    /// Открывает (или создаёт) зашифрованную БД по пути и применяет миграции до актуальной схемы.
    /// `key` — ключ шифрования (генерируется из OS keyring на стороне модуля защиты — сюда приходит уже готовый хеш).
    pub fn open<P: AsRef<Path>>(
        path: P,
        key: &str,
    ) -> Result<Self> {
        let conn = Connection::open(path)?;

        // SQLCipher-ключ должен быть установлен первым запросом, до любых других операций
        conn.pragma_update(None, "key", key)?;

        // WAL — чтение не блокируется записью (важно при среднем потоке сообщений + UI читает историю одновременно)
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "cache_size", -2000)?;

        let db = Database { conn };
        db.migrate()?;
        Ok(db)
    }

    /// Применяет последовательно все недостающие миграции в одной транзакции,
    /// чтобы сбой посередине не оставил БД в половинчатом состоянии.
    fn migrate(&self) -> Result<()> {
        let version: i32 = self.conn.query_row(
            "PRAGMA user_version",
            [],
            |row| row.get(0),
        )?;

        if version >= CURRENT_SCHEMA_VERSION {
            return Ok(());
        }

        self.conn.execute_batch("BEGIN;")?;

        let result =
            self.run_migrations(version).and_then(|_| {
                self.conn.pragma_update(
                    None,
                    "user_version",
                    CURRENT_SCHEMA_VERSION,
                )
            });

        match result {
            Ok(()) => {
                self.conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                // откат при любой ошибке посреди миграции — старая схема остаётся целой и рабочей
                let _ =
                    self.conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    /// Последовательные шаги миграции. Каждый `if version < N` — отдельная версия схемы,
    /// выполняется ровно один раз для каждой БД. Старые ветки никогда не редактируются задним числом —
    /// только добавляются новые.
    fn run_migrations(
        &self,
        from_version: i32,
    ) -> Result<()> {
        if from_version < 1 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS settings (
                    key         TEXT PRIMARY KEY,
                    value       TEXT NOT NULL,
                    updated_at  INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS chats (
                    id          INTEGER PRIMARY KEY AUTOINCREMENT,
                    title       TEXT,
                    created_at  INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS messages (
                    id          INTEGER PRIMARY KEY AUTOINCREMENT,
                    chat_id     INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                    role        TEXT NOT NULL,
                    content     TEXT NOT NULL,
                    created_at  INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_messages_chat_id ON messages(chat_id);
                ",
            )?;
        }

        if from_version < 2 {
            // Цитаты/ответы хранятся как произвольный текст (не FK на другое сообщение) —
            // совпадает с тем, как UI уже работает с цитатами/ответами (App/app/chat/messages/message.rs).
            // Вложения — отдельная таблица, потому что их может быть несколько на сообщение.
            self.conn.execute_batch(
                "
                ALTER TABLE messages ADD COLUMN quote TEXT;
                ALTER TABLE messages ADD COLUMN reply_to TEXT;

                CREATE TABLE IF NOT EXISTS message_attachments (
                    id          INTEGER PRIMARY KEY AUTOINCREMENT,
                    message_id  INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                    name        TEXT NOT NULL,
                    path        TEXT NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_attachments_message_id ON message_attachments(message_id);
                ",
            )?;
        }

        if from_version < 3 {
            self.conn.execute_batch(
                "ALTER TABLE messages ADD COLUMN elapsed_seconds REAL CHECK(elapsed_seconds >= 0);",
            )?;
        }

        if from_version < 4 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS material_blobs (
                    path        TEXT PRIMARY KEY,
                    name        TEXT NOT NULL,
                    mime        TEXT NOT NULL,
                    size        INTEGER NOT NULL CHECK(size >= 0),
                    data        BLOB NOT NULL,
                    thumbnail   TEXT,
                    updated_at  INTEGER NOT NULL
                );
                ",
            )?;
        }

        Ok(())
    }

    // ---------- settings (key-value, updated_at для будущей cloud-синхронизации) ----------

    pub fn set_setting(
        &self,
        key: &str,
        value: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at
             WHERE settings.value IS NOT excluded.value",
            params![key, value, now()],
        )?;
        Ok(())
    }

    /// Читает настройку по ключу без изменения схемы.
    pub fn get_setting(
        &self,
        key: &str,
    ) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
    }

    /// Возвращает сохранённые настройки для совместимого экспорта.
    pub fn all_settings(
        &self,
    ) -> Result<Vec<(String, String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT key, value, updated_at FROM settings",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.collect()
    }

    /// SQLCipher export сохраняет целостный снимок с новым ключом; WAL не копируется вслепую.
    pub fn export_encrypted(
        &self,
        path: &Path,
        key: &str,
    ) -> Result<()> {
        if path.exists() {
            return Err(rusqlite::Error::InvalidPath(
                path.to_owned(),
            ));
        }
        self.conn.execute(
            "ATTACH DATABASE ?1 AS xopilot_export KEY ?2",
            params![path.to_string_lossy(), key],
        )?;
        let result=self.conn.execute_batch(&format!("SELECT sqlcipher_export('xopilot_export'); PRAGMA xopilot_export.user_version = {CURRENT_SCHEMA_VERSION};"));
        let detach = self.conn.execute_batch(
            "DETACH DATABASE xopilot_export",
        );
        if result.is_err() || detach.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result?;
        detach
    }

    // ---------- chats / messages ----------

    pub fn create_chat(&self, title: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO chats (title, created_at) VALUES (?1, ?2)",
            params![title, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Создаёт чат и сохраняет связанные настройки в одной транзакции.
    pub fn create_chat_with<E>(
        &self,
        title: &str,
        configure: impl FnOnce(
            i64,
        )
            -> std::result::Result<(), E>,
    ) -> std::result::Result<i64, E>
    where
        E: From<rusqlite::Error>,
    {
        let transaction =
            self.conn.unchecked_transaction()?;
        let id = self.create_chat(title)?;
        configure(id)?;
        transaction.commit()?;
        Ok(id)
    }

    /// Копирует историю до выбранной реплики включительно, не изменяя исходный чат.
    pub fn branch_chat(
        &self,
        chat_id: i64,
        message_id: i64,
    ) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let title: String = tx.query_row(
            "SELECT COALESCE(c.title, '') FROM chats c JOIN messages m ON m.chat_id=c.id WHERE c.id=?1 AND m.id=?2",
            params![chat_id, message_id],
            |row| row.get(0),
        )?;
        let branch = self.create_chat("Ветка")?;
        let title = title.trim();
        let name = if title.is_empty() {
            format!("Ветка №{branch}")
        } else {
            format!("Ветка №{branch} — {title}")
        };
        self.rename_chat(branch, &name)?;

        let prefix = {
            let mut source = tx.prepare(
                "SELECT id, reply_to FROM messages WHERE chat_id=?1 AND id<=?2 ORDER BY id",
            )?;
            source
                .query_map(
                    params![chat_id, message_id],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, Option<String>>(
                                1,
                            )?,
                        ))
                    },
                )?
                .collect::<Result<Vec<_>>>()?
        };
        let mut ids =
            std::collections::HashMap::with_capacity(
                prefix.len(),
            );
        {
            let mut copy = tx.prepare(
                "INSERT INTO messages(chat_id,role,content,quote,reply_to,created_at,elapsed_seconds)
                 SELECT ?1,role,content,quote,reply_to,created_at,elapsed_seconds FROM messages WHERE id=?2",
            )?;
            let mut attachments = tx.prepare(
                "INSERT INTO message_attachments(message_id,name,path)
                 SELECT ?1,name,path FROM message_attachments WHERE message_id=?2 ORDER BY id",
            )?;
            for (old, _) in &prefix {
                copy.execute(params![branch, old])?;
                let new = tx.last_insert_rowid();
                ids.insert(*old, new);
                attachments.execute(params![new, old])?;
            }
        }
        for (old, reply) in prefix {
            if let Some(target) = reply.as_deref().and_then(
                StoredMessage::parse_reply_reference,
            ) {
                // Как при синхронизации: 0 означает недоступный оригинал.
                let reply = StoredMessage::reply_reference(
                    ids.get(&target).copied().unwrap_or(0),
                );
                tx.execute(
                    "UPDATE messages SET reply_to=?1 WHERE id=?2",
                    params![reply, ids[&old]],
                )?;
            }
        }
        tx.commit()?;
        Ok(branch)
    }

    /// Полная версия: с цитатой/ответом и списком вложений (имя, путь).
    #[allow(clippy::too_many_arguments)] // Сохраняем контракт нативного хранилища.
    pub fn add_message_full(
        &self,
        chat_id: i64,
        role: &str,
        content: &str,
        quote: Option<&str>,
        reply_to: Option<&str>,
        attachments: &[(String, String)],
        elapsed_seconds: Option<f64>,
    ) -> Result<i64> {
        if elapsed_seconds
            .is_some_and(|v| !v.is_finite() || v < 0.0)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let transaction =
            self.conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO messages (chat_id, role, content, quote, reply_to, created_at, elapsed_seconds) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![chat_id, role, content, quote, reply_to, now(), elapsed_seconds],
        )?;
        let message_id = transaction.last_insert_rowid();

        for (name, path) in attachments {
            transaction.execute(
                "INSERT INTO message_attachments (message_id, name, path) VALUES (?1, ?2, ?3)",
                params![message_id, name, path],
            )?;
        }

        transaction.commit()?;
        Ok(message_id)
    }

    /// Записывает реплику чата и возвращает её без повторной загрузки всей ленты.
    /// При отправке пользователя заодно очищает сохранённый черновик и задаёт название пустого чата.
    #[allow(clippy::too_many_arguments)]
    pub fn append_chat_message(
        &self,
        chat_id: i64,
        role: &str,
        content: &str,
        reply_to_id: Option<i64>,
        attachments: &[(String, String)],
        elapsed_seconds: Option<f64>,
        clear_draft: bool,
    ) -> Result<StoredMessage> {
        self.append_chat_message_with(
            chat_id,
            role,
            content,
            reply_to_id,
            attachments,
            elapsed_seconds,
            clear_draft,
            |_| Ok::<_, rusqlite::Error>(()),
        )
    }

    /// Выполняет связанные записи до фиксации реплики.
    #[allow(clippy::too_many_arguments)]
    pub fn append_chat_message_with<E>(
        &self,
        chat_id: i64,
        role: &str,
        content: &str,
        reply_to_id: Option<i64>,
        attachments: &[(String, String)],
        elapsed_seconds: Option<f64>,
        clear_draft: bool,
        after_insert: impl FnOnce(
            i64,
        )
            -> std::result::Result<(), E>,
    ) -> std::result::Result<StoredMessage, E>
    where
        E: From<rusqlite::Error>,
    {
        let tx = self.conn.unchecked_transaction()?;
        let reply_to = if let Some(id) = reply_to_id {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE chat_id=?1 AND id=?2)",
                params![chat_id, id],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(
                    rusqlite::Error::QueryReturnedNoRows
                        .into(),
                );
            }
            Some(StoredMessage::reply_reference(id))
        } else {
            None
        };
        let created_at = now();
        tx.execute(
            "INSERT INTO messages(chat_id,role,content,reply_to,created_at,elapsed_seconds) VALUES(?1,?2,?3,?4,?5,?6)",
            params![chat_id, role, content, reply_to, created_at, elapsed_seconds],
        )?;
        let id = tx.last_insert_rowid();
        for (name, path) in attachments {
            tx.execute(
                "INSERT INTO message_attachments(message_id,name,path) VALUES(?1,?2,?3)",
                params![id, name, path],
            )?;
        }
        if role == "user" {
            let title = if content.trim().is_empty() {
                attachments
                    .first()
                    .map_or("Новый чат", |file| {
                        file.0.as_str()
                    })
            } else {
                content.trim()
            };
            tx.execute(
                "UPDATE chats SET title=?2 WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM messages WHERE chat_id=?1 AND id<>?3)",
                params![chat_id, title.chars().take(50).collect::<String>(), id],
            )?;
        }
        if clear_draft {
            tx.execute(
                "DELETE FROM settings WHERE key=?1",
                [format!("draft:{chat_id}")],
            )?;
        }
        after_insert(id)?;
        tx.commit()?;
        Ok(StoredMessage {
            id,
            role: role.into(),
            content: content.into(),
            quote: None,
            reply_to,
            attachments: attachments.to_vec(),
            created_at,
            elapsed_seconds,
        })
    }

    /// Правит текст уже отправленного сообщения (редактирование в UI). Цитату/ответ/вложения пока не трогает (известное ограничение, будет расширено при необходимости).
    /// Возвращает Ok(false), если сообщение с таким id не найдено.
    pub fn update_message(
        &self,
        message_id: i64,
        content: &str,
    ) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE messages SET content = ?1 WHERE id = ?2",
            params![content, message_id],
        )?;
        Ok(affected > 0)
    }

    /// Меняет только текст в указанном чате, если исходная версия не была изменена.
    pub fn update_message_if_current(
        &self,
        chat_id: i64,
        message_id: i64,
        expected: &str,
        content: &str,
    ) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE messages SET content=?1 WHERE chat_id=?2 AND id=?3 AND content=?4",
            params![content, chat_id, message_id, expected],
        )?;
        Ok(affected > 0)
    }

    /// Обновляет текст и связанные поля сообщения, сохраняя его ID.
    pub fn update_message_full(
        &self,
        message_id: i64,
        content: &str,
        attachments: &[(String, String)],
    ) -> Result<bool> {
        let transaction =
            self.conn.unchecked_transaction()?;
        let affected = transaction.execute(
            "UPDATE messages SET content = ?1 WHERE id = ?2",
            params![content, message_id],
        )?;
        if affected == 0 {
            return Ok(false);
        }
        transaction.execute(
            "DELETE FROM message_attachments WHERE message_id = ?1",
            params![message_id],
        )?;
        for (name, path) in attachments {
            transaction.execute(
                "INSERT INTO message_attachments (message_id, name, path) VALUES (?1, ?2, ?3)",
                params![message_id, name, path],
            )?;
        }
        transaction.commit()?;
        Ok(true)
    }

    /// Записывает длительность ответа после завершения генерации.
    pub fn set_message_elapsed(
        &self,
        message_id: i64,
        seconds: f64,
    ) -> Result<bool> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(self.conn.execute(
            "UPDATE messages SET elapsed_seconds=?1 WHERE id=?2",
            params![seconds, message_id],
        )? > 0)
    }

    /// Stream recent text only. The caller stops once the context budget is full.
    pub fn visit_chat_text(
        &self,
        chat: Option<i64>,
        mut visit: impl FnMut(
            i64,
            &str,
            i64,
            &str,
            &str,
        ) -> bool,
    ) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.title, m.id, m.role, m.content FROM messages m
             JOIN chats c ON c.id=m.chat_id
             WHERE (?1 IS NULL OR m.chat_id=?1) AND m.role IN ('user','assistant','ai')
             ORDER BY m.id DESC LIMIT 2000",
        )?;
        let mut rows = stmt.query([chat])?;
        while let Some(row) = rows.next()? {
            if !visit(
                row.get(0)?,
                &row.get::<_, Option<String>>(1)?
                    .unwrap_or_default(),
                row.get(2)?,
                &row.get::<_, String>(3)?,
                &row.get::<_, String>(4)?,
            ) {
                break;
            }
        }
        Ok(())
    }

    /// Загружает сообщения чата в порядке истории со всеми вложениями.
    pub fn get_messages(
        &self,
        chat_id: i64,
    ) -> Result<Vec<StoredMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, role, content, quote, reply_to, created_at, elapsed_seconds FROM messages WHERE chat_id = ?1 ORDER BY id ASC",
        )?;
        let rows =
            stmt.query_map(params![chat_id], |row| {
                Ok(StoredMessage {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    content: row.get(2)?,
                    quote: row.get(3)?,
                    reply_to: row.get(4)?,
                    attachments: Vec::new(),
                    created_at: row.get(5)?,
                    elapsed_seconds: row.get(6)?,
                })
            })?;
        let mut messages =
            rows.collect::<Result<Vec<_>>>()?;

        // N+1 на вложения — нормально для локального десктопа и типичного размера чата; при необходимости легко заменить на JOIN.
        let mut attach_stmt = self.conn.prepare(
            "SELECT name, path FROM message_attachments WHERE message_id = ?1 ORDER BY id ASC",
        )?;
        for message in messages.iter_mut() {
            let attachments = attach_stmt
                .query_map(params![message.id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<Vec<_>>>()?;
            message.attachments = attachments;
        }

        Ok(messages)
    }

    /// Возвращает доступные ID, названия и даты разговоров.
    pub fn list_chats(
        &self,
    ) -> Result<Vec<(i64, String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, COALESCE(title, ''), created_at FROM chats ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.collect()
    }

    /// Список материалов текущей базы без загрузки тел сообщений.
    pub fn list_materials(
        &self,
    ) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT a.name, a.path FROM message_attachments a
             JOIN messages m ON m.id = a.message_id
             JOIN chats c ON c.id = m.chat_id ORDER BY a.name, a.path",
        )?;
        stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
    }

    /// Сохраняет файл материала и необязательную миниатюру в SQLCipher.
    pub fn put_material_blob(
        &self,
        path: &str,
        name: &str,
        mime: &str,
        data: &[u8],
        thumbnail: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO material_blobs (path, name, mime, size, data, thumbnail, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
                 name = excluded.name,
                 mime = excluded.mime,
                 size = excluded.size,
                 data = excluded.data,
                 thumbnail = excluded.thumbnail,
                 updated_at = excluded.updated_at",
            params![
                path,
                name,
                mime,
                data.len() as i64,
                data,
                thumbnail,
                now()
            ],
        )?;
        Ok(())
    }

    /// Метаданные материала в БД без чтения всего BLOB.
    #[allow(clippy::type_complexity)]
    pub fn get_material_meta(
        &self,
        path: &str,
    ) -> Result<Option<(String, String, i64, Option<String>)>>
    {
        let mut stmt = self.conn.prepare(
            "SELECT name, mime, size, thumbnail FROM material_blobs WHERE path = ?1",
        )?;
        let mut rows =
            stmt.query_map(params![path], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                ))
            })?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Читает содержимое материала из БД.
    pub fn get_material_blob(
        &self,
        path: &str,
    ) -> Result<Option<(String, String, Vec<u8>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT name, mime, data FROM material_blobs WHERE path = ?1",
        )?;
        let mut rows =
            stmt.query_map(params![path], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Удаляет кэшированное тело материала из БД.
    pub fn delete_material_blob(
        &self,
        path: &str,
    ) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM material_blobs WHERE path = ?1",
            params![path],
        )? > 0)
    }

    /// Переименовывает материал в БД и связанных вложениях.
    pub fn rename_material_blob(
        &self,
        path: &str,
        new_name: &str,
    ) -> Result<bool> {
        let updated_blob = self.conn.execute(
            "UPDATE material_blobs SET name = ?1, updated_at = ?2 WHERE path = ?3",
            params![new_name, now(), path],
        )?;
        let updated_attach = self.conn.execute(
            "UPDATE message_attachments SET name = ?1 WHERE path = ?2",
            params![new_name, path],
        )?;
        Ok(updated_blob > 0 || updated_attach > 0)
    }

    /// Меняет название чата, не создавая новую историю.
    pub fn rename_chat(
        &self,
        chat_id: i64,
        title: &str,
    ) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE chats SET title = ?1 WHERE id = ?2",
            params![title, chat_id],
        )? > 0)
    }

    /// Не заменяет название, которое уже изменилось после запуска генерации.
    pub fn rename_chat_if(
        &self,
        chat_id: i64,
        old: &str,
        title: &str,
    ) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE chats SET title = ?1 WHERE id = ?2 AND COALESCE(title, '') = ?3",
            params![title, chat_id, old],
        )? > 0)
    }

    /// Обновляет название и связанные настройки в одной транзакции.
    pub fn rename_chat_with<T, E>(
        &self,
        chat_id: i64,
        title: &str,
        update: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<Option<T>, E>
    where
        E: From<rusqlite::Error>,
    {
        let transaction =
            self.conn.unchecked_transaction()?;
        if !self.rename_chat(chat_id, title)? {
            return Ok(None);
        }
        let result = update()?;
        transaction.commit()?;
        Ok(Some(result))
    }

    /// Собирает краткие сведения о разговорах для навигации.
    pub fn list_chat_summaries(
        &self,
    ) -> Result<Vec<(i64, String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, COALESCE(c.title, ''), COUNT(m.id) FROM chats c
             LEFT JOIN messages m ON m.chat_id = c.id
             GROUP BY c.id ORDER BY COALESCE(MAX(m.created_at), c.created_at) DESC, c.id DESC",
        )?;
        stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect()
    }

    /// Удаляет все сообщения чата (вложения удаляются каскадно через FK). Сам чат остаётся.
    pub fn clear_chat_messages(
        &self,
        chat_id: i64,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM settings WHERE key IN (SELECT 'agent_actions_v1:' || id FROM messages WHERE chat_id=?1) OR key='agent_trace:' || ?1",params![chat_id])?;
        tx.execute(
            "DELETE FROM messages WHERE chat_id=?1",
            params![chat_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Удаляет ответы выбранного чата и сохраняет состояние повторного запроса атомарно.
    pub fn replace_chat_replies<E>(
        &self,
        chat_id: i64,
        reply_ids: &[i64],
        update_request: impl FnOnce() -> std::result::Result<
            (),
            E,
        >,
    ) -> std::result::Result<(), E>
    where
        E: From<rusqlite::Error>,
    {
        let tx = self.conn.unchecked_transaction()?;
        for id in reply_ids {
            let deleted = tx.execute(
                "DELETE FROM messages WHERE chat_id=?1 AND id=?2 AND role IN ('ai', 'assistant')",
                params![chat_id, id],
            )?;
            if deleted != 1 {
                return Err(
                    rusqlite::Error::QueryReturnedNoRows
                        .into(),
                );
            }
        }
        update_request()?;
        tx.commit()?;
        Ok(())
    }

    /// Удаляет сообщение вместе с его карточками агента в одной транзакции.
    pub fn delete_message(
        &self,
        message_id: i64,
    ) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM settings WHERE key='agent_actions_v1:' || ?1",
            params![message_id],
        )?;
        let deleted = tx.execute(
            "DELETE FROM messages WHERE id=?1",
            params![message_id],
        )? > 0;
        tx.commit()?;
        Ok(deleted)
    }

    /// Каскадно удаляет чат и его действия; освободившийся ID не унаследует старый журнал.
    pub fn delete_chat(
        &self,
        chat_id: i64,
    ) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM settings WHERE key IN (SELECT 'agent_actions_v1:' || id FROM messages WHERE chat_id=?1)
             OR key IN (SELECT 'chat_request_v1:' || id FROM messages WHERE chat_id=?1)
             OR key='agent_trace:' || ?1",
            params![chat_id],
        )?;
        let deleted = tx.execute(
            "DELETE FROM chats WHERE id=?1",
            params![chat_id],
        )? > 0;
        if deleted {
            tx.execute("DELETE FROM settings WHERE key='draft:' || ?1", params![chat_id])?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Пути вложений конкретного чата до его удаления.
    pub fn chat_attachment_paths(
        &self,
        chat_id: i64,
    ) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT a.path FROM message_attachments a
             JOIN messages m ON m.id = a.message_id
             WHERE m.chat_id = ?1",
        )?;
        stmt.query_map([chat_id], |row| row.get(0))?
            .collect()
    }

    /// Значения настроек по префиксу ключа (например, `draft:`).
    pub fn setting_values_with_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<String>> {
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("{escaped}%");
        let mut stmt = self.conn.prepare(
            "SELECT value FROM settings WHERE key LIKE ?1 ESCAPE '\\'",
        )?;
        stmt.query_map([pattern], |row| row.get(0))?
            .collect()
    }

    /// Общее число сообщений во всех чатах — для статистики на странице «Аккаунт».
    /// A consistent semantic snapshot for the account-scoped sync bridge.
    pub fn sync_chat_snapshot(
        &self,
        chat_id: i64,
    ) -> Result<Option<String>> {
        let header: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT COALESCE(title,''),created_at FROM chats WHERE id=?1",
                [chat_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        header
            .map(|(title, created_at)| {
                let messages = self.get_messages(chat_id)?;
                let positions: std::collections::HashMap<_, _> = messages
                    .iter()
                    .enumerate()
                    .map(|(index, message)| (message.id, index))
                    .collect();
                let messages: Vec<_> = messages
                    .iter()
                    .map(|message| {
                        let mut value = serde_json::json!(message);
                        if let Some(id) = message.reply_to_id() {
                            value["reply_to"] = serde_json::Value::Null;
                            value["reply_to_index"] = serde_json::json!(positions.get(&id));
                        }
                        value
                    })
                    .collect();
                Ok(serde_json::json!({"title":title,"created_at":created_at,"messages":messages}).to_string())
            })
            .transpose()
    }
    /// CAS preserves concurrent local edits; chat and sync receipt commit together.
    pub fn apply_sync_chat(
        &self,
        chat_id: Option<i64>,
        expected: Option<&str>,
        payload: Option<&str>,
        ledger_key: &str,
        ledger: &str,
    ) -> Result<Option<i64>> {
        let tx = self.conn.unchecked_transaction()?;
        if let Some(id) = chat_id
            && self.sync_chat_snapshot(id)?.as_deref()
                != expected
        {
            return Ok(None);
        }
        let id = if let Some(payload) = payload {
            let value: serde_json::Value =
                serde_json::from_str(payload).map_err(
                    |_| rusqlite::Error::InvalidQuery,
                )?;
            let title = value["title"]
                .as_str()
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let created = value["created_at"]
                .as_i64()
                .unwrap_or_else(now);
            let messages: Vec<StoredMessage> =
                serde_json::from_value(
                    value["messages"].clone(),
                )
                .map_err(|_| {
                    rusqlite::Error::InvalidQuery
                })?;
            let id = if let Some(id) = chat_id {
                tx.execute(
                    "UPDATE chats SET title=?1,created_at=?2 WHERE id=?3",
                    params![title, created, id],
                )?;
                tx.execute(
                    "DELETE FROM messages WHERE chat_id=?1",
                    [id],
                )?;
                id
            } else {
                tx.execute(
                    "INSERT INTO chats(title,created_at) VALUES(?1,?2)",
                    params![title, created],
                )?;
                tx.last_insert_rowid()
            };
            let mut ids =
                Vec::with_capacity(messages.len());
            for (index, m) in
                messages.into_iter().enumerate()
            {
                if m.elapsed_seconds.is_some_and(|v| {
                    !v.is_finite() || v < 0.0
                }) {
                    return Err(
                        rusqlite::Error::InvalidQuery,
                    );
                }
                let reply_to = if let Some(position) = value
                    ["messages"][index]
                    .get("reply_to_index")
                {
                    let target = position
                        .as_u64()
                        .and_then(|index| {
                            usize::try_from(index).ok()
                        })
                        .and_then(|index| {
                            ids.get(index).copied()
                        });
                    // Ноль обозначает удалённый оригинал. Чужой локальный ID не переносим.
                    Some(StoredMessage::reply_reference(
                        target.unwrap_or(0),
                    ))
                } else {
                    m.reply_to
                };
                tx.execute("INSERT INTO messages(chat_id,role,content,quote,reply_to,created_at,elapsed_seconds) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,m.role,m.content,m.quote,reply_to,m.created_at,m.elapsed_seconds])?;
                let mid = tx.last_insert_rowid();
                ids.push(mid);
                for (name, path) in m.attachments {
                    tx.execute(
                        "INSERT INTO message_attachments(message_id,name,path) VALUES(?1,?2,?3)",
                        params![mid, name, path],
                    )?;
                }
            }
            id
        } else {
            if let Some(id) = chat_id {
                tx.execute(
                    "DELETE FROM chats WHERE id=?1",
                    [id],
                )?;
            }
            chat_id.unwrap_or(0)
        };
        let mut receipt: serde_json::Value =
            serde_json::from_str(ledger).map_err(|_| {
                rusqlite::Error::InvalidQuery
            })?;
        if let Some(entity) = receipt
            .get("applying")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
        {
            let entry = receipt
                .get_mut("records")
                .and_then(|v| v.as_object_mut())
                .and_then(|v| v.get_mut(&entity))
                .and_then(|v| v.as_object_mut())
                .ok_or(rusqlite::Error::InvalidQuery)?;
            entry.insert(
                "local_id".into(),
                serde_json::json!(id),
            );
            receipt
                .as_object_mut()
                .ok_or(rusqlite::Error::InvalidQuery)?
                .remove("applying");
        }
        tx.execute("INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",params![ledger_key,receipt.to_string(),now()])?;
        tx.commit()?;
        Ok(Some(id))
    }
    /// Применяет разрешённые поля синхронизации, сохраняя локальные настройки.
    pub fn apply_sync_settings(
        &self,
        expected: &[(String, Option<String>)],
        updates: &[(String, String)],
    ) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        for (key, value) in expected {
            let current: Option<String> = tx
                .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                    r.get(0)
                })
                .optional()?;
            if &current != value {
                return Ok(false);
            }
        }
        for (key, value) in updates {
            tx.execute("INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at WHERE settings.value IS NOT excluded.value",params![key,value,now()])?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Подсчитывает сообщения в зашифрованной базе.
    pub fn total_message_count(&self) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM messages",
            [],
            |row| row.get(0),
        )
    }

    /// Текущая версия схемы этой ОТКРЫТОЙ БД (полезно для диагностики/UI «O приложении»).
    pub fn schema_version(&self) -> Result<i32> {
        self.conn.query_row(
            "PRAGMA user_version",
            [],
            |row| row.get(0),
        )
    }

    /// Сбрасывает накопленные страницы WAL в основной файл базы и усекает журнал.
    pub fn checkpoint_wal(&self) -> Result<()> {
        self.conn.query_row(
            "PRAGMA wal_checkpoint(TRUNCATE)",
            [],
            |row| {
                let _busy: i64 = row.get(0)?;
                let _log: i64 = row.get(1)?;
                let _checkpointed: i64 = row.get(2)?;
                let _ = self
                    .conn
                    .execute_batch("PRAGMA shrink_memory;");
                Ok(())
            },
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod branch_tests;

/// Возвращает текущее время для метаданных записей.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
