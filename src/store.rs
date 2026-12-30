use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::generation::{Generation, Thinking};
use crate::usage::{Counts, Filter, PAGE_LEN, Page, Usage};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::model::{
    AiConfig, CATEGORIES, Category, Config, DAILY_MS, Entry, Kind, MAX_CLIP_BYTES, PAGE_SIZE,
    Prepared, Representation, Snapshot, now_ms,
};

const EXTERNAL_ASSET_MIN: usize = 256 * 1024;
const STORAGE_BUDGET: i64 = 256 * 1024 * 1024;
const UNDO_MS: i64 = 8_000;
const SEARCH_BYTES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateTextOutcome {
    Updated {
        merged_unprotected: bool,
        merged_protected: bool,
    },
    Conflict {
        favorite: bool,
        has_note: bool,
        in_group: bool,
    },
}

pub struct Store {
    conn: Connection,
    assets: PathBuf,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        let assets = root.join("payloads");
        let mut directories = DirBuilder::new();
        directories.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directories.mode(0o700);
        }
        directories.create(&assets).context("创建本地数据目录")?;
        let conn = Connection::open(root.join("history.sqlite3")).context("打开剪贴板历史")?;
        conn.busy_timeout(Duration::from_secs(2))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS preferences(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1), enabled INTEGER NOT NULL,
                 max_entries INTEGER NOT NULL, retention_days INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO preferences VALUES(1,1,100,30);
             CREATE TABLE IF NOT EXISTS ui_preferences(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                 appearance TEXT NOT NULL DEFAULT 'system'
             );
             INSERT OR IGNORE INTO ui_preferences VALUES(1,'system');
             CREATE TABLE IF NOT EXISTS extra_preferences(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                 color_theme TEXT NOT NULL DEFAULT 'graphite',
                 filename_template TEXT NOT NULL DEFAULT '折页_$yyyy-MM-dd_HH-mm-ss$',
                 toggle_pins_shortcut TEXT NOT NULL DEFAULT '',
                 show_dock_icon INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS shortcuts(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1), history INTEGER NOT NULL,
                 capture INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO shortcuts VALUES(1,'Alt+Shift+V','Alt+Shift+S');
             CREATE TABLE IF NOT EXISTS screenshot_preferences(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                 directory TEXT, format TEXT NOT NULL, record_history INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO screenshot_preferences VALUES(1,NULL,'png',0);
             CREATE TABLE IF NOT EXISTS ai_settings(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1), provider TEXT NOT NULL,
                 endpoint TEXT NOT NULL, model TEXT NOT NULL
             );
             INSERT OR IGNORE INTO ai_settings VALUES(1,'OpenAI','https://api.openai.com/v1','');
             CREATE TABLE IF NOT EXISTS ai_processing(
                 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                 vision_model TEXT NOT NULL DEFAULT '', translation TEXT NOT NULL DEFAULT '',
                 extraction TEXT NOT NULL DEFAULT '', summary TEXT NOT NULL DEFAULT '',
                 image_ocr TEXT NOT NULL DEFAULT '', image_extraction TEXT NOT NULL DEFAULT ''
             );
             INSERT OR IGNORE INTO ai_processing(singleton) VALUES(1);
             CREATE TABLE IF NOT EXISTS ai_generation(
                 image INTEGER PRIMARY KEY CHECK(image IN (0,1)),
                 thinking TEXT NOT NULL, max_tokens INTEGER NOT NULL,
                 timeout_secs INTEGER NOT NULL, temperature INTEGER, top_p INTEGER
             );
             CREATE TABLE IF NOT EXISTS token_usage(
                 id INTEGER PRIMARY KEY, created_ms INTEGER NOT NULL,
                 task INTEGER NOT NULL, model TEXT NOT NULL,
                 input INTEGER, output INTEGER, total INTEGER,
                 cache_read INTEGER, cache_write INTEGER, reasoning INTEGER, limited INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS token_usage_time ON token_usage(created_ms DESC, id DESC);
             CREATE TABLE IF NOT EXISTS history(
                 id INTEGER PRIMARY KEY AUTOINCREMENT, digest TEXT NOT NULL UNIQUE, copied_at INTEGER NOT NULL,
                 kind TEXT NOT NULL, title TEXT NOT NULL, preview TEXT NOT NULL, searchable TEXT NOT NULL,
                 characters INTEGER NOT NULL, file_count INTEGER NOT NULL,
                 width INTEGER, height INTEGER, source TEXT, source_inferred INTEGER NOT NULL,
                 favorite INTEGER NOT NULL DEFAULT 0, recent INTEGER NOT NULL DEFAULT 1,
                 size INTEGER NOT NULL, note TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS history_recent ON history(recent,copied_at DESC,id DESC);
             CREATE INDEX IF NOT EXISTS history_kind ON history(kind,recent,copied_at DESC,id DESC);
             CREATE TABLE IF NOT EXISTS storage_size(singleton INTEGER PRIMARY KEY CHECK(singleton=1), size INTEGER NOT NULL);
             INSERT OR IGNORE INTO storage_size SELECT 1, COALESCE(SUM(size),0) FROM history;
             CREATE TRIGGER IF NOT EXISTS history_size_insert AFTER INSERT ON history
                 BEGIN UPDATE storage_size SET size=size+NEW.size WHERE singleton=1; END;
             CREATE TRIGGER IF NOT EXISTS history_size_delete AFTER DELETE ON history
                 BEGIN UPDATE storage_size SET size=size-OLD.size WHERE singleton=1; END;
             CREATE TABLE IF NOT EXISTS representation(
                 history_id INTEGER NOT NULL REFERENCES history(id) ON DELETE CASCADE,
                 item INTEGER NOT NULL, ordinal INTEGER NOT NULL, format TEXT NOT NULL,
                 payload BLOB, asset TEXT, CHECK((payload IS NULL) <> (asset IS NULL)),
                 PRIMARY KEY(history_id,item,ordinal)
             );
             CREATE INDEX IF NOT EXISTS representation_asset ON representation(asset);
             CREATE TABLE IF NOT EXISTS thumbnail(
                 history_id INTEGER PRIMARY KEY REFERENCES history(id) ON DELETE CASCADE, png BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS collection(
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, removed_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS collection_item(
                 collection_id INTEGER NOT NULL REFERENCES collection(id) ON DELETE CASCADE,
                 history_id INTEGER NOT NULL REFERENCES history(id) ON DELETE CASCADE,
                 PRIMARY KEY(collection_id,history_id)
             );
             CREATE INDEX IF NOT EXISTS collection_item_history ON collection_item(history_id);
             CREATE TABLE IF NOT EXISTS category_order(
                 category_id TEXT PRIMARY KEY, position INTEGER NOT NULL
             );",
        )?;
        let _ = conn.execute(
            "ALTER TABLE extra_preferences ADD COLUMN show_dock_icon INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE extra_preferences ADD COLUMN experimental_oneocr INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE extra_preferences ADD COLUMN experimental_ocr_before_ai INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE token_usage ADD COLUMN duration_ms INTEGER",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE history ADD COLUMN note TEXT NOT NULL DEFAULT ''",
            [],
        );
        conn.execute(
            "INSERT OR IGNORE INTO extra_preferences(singleton, color_theme, filename_template, toggle_pins_shortcut, show_dock_icon) VALUES(1,'graphite','折页_$yyyy-MM-dd_HH-mm-ss$','',0)",
            [],
        )?;
        Ok(Self { conn, assets })
    }

    pub fn config(&self) -> Result<Config> {
        let mut generation = Box::new([Generation::default(); 2]);
        let mut stmt = self.conn.prepare_cached(
            "SELECT image,thinking,max_tokens,timeout_secs,temperature,top_p FROM ai_generation",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            generation[row.get::<_, bool>(0)? as usize] = Generation {
                thinking: Thinking::from_key(&row.get::<_, String>(1)?),
                max_tokens: row.get(2)?,
                timeout_secs: row.get(3)?,
                temperature: row.get(4)?,
                top_p: row.get(5)?,
            };
        }
        let appearance = self
            .conn
            .query_row(
                "SELECT appearance FROM ui_preferences WHERE singleton=1",
                [],
                |row| row.get::<_, String>(0),
            )
            .map(|s| crate::model::Appearance::from_sql(&s))
            .unwrap_or_default();
        let (
            color_theme,
            filename_template,
            toggle_pins_shortcut,
            show_dock_icon,
            experimental_oneocr,
            experimental_ocr_before_ai,
        ) = self
            .conn
            .query_row(
                "SELECT color_theme,filename_template,toggle_pins_shortcut,show_dock_icon,experimental_oneocr,experimental_ocr_before_ai FROM extra_preferences WHERE singleton=1",
                [],
                |row| {
                    Ok((
                        crate::model::ColorTheme::from_sql(&row.get::<_, String>(0)?),
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, bool>(4)?,
                        row.get::<_, bool>(5)?,
                    ))
                },
            )
            .unwrap_or_else(|_| {
                (
                    crate::model::ColorTheme::Graphite,
                    crate::model::DEFAULT_FILENAME_TEMPLATE.into(),
                    String::new(),
                    false,
                    false,
                    false,
                )
            });
        Ok(self.conn.query_row(
            "SELECT enabled,max_entries,retention_days,CAST(history AS TEXT),CAST(capture AS TEXT),
                    directory,format,record_history,provider,endpoint,model,
                    vision_model,translation,extraction,summary,image_ocr,image_extraction
             FROM preferences JOIN shortcuts USING (singleton)
             JOIN screenshot_preferences USING (singleton) JOIN ai_settings USING (singleton)
             JOIN ai_processing USING (singleton) WHERE singleton=1",
            [],
            |row| {
                let mut ai = AiConfig {
                    provider: row.get(8)?,
                    endpoint: row.get(9)?,
                    model: row.get(10)?,
                    vision_model: row.get(11)?,
                    generation,
                    prompts: Box::new([
                        row.get(12)?,
                        row.get(13)?,
                        row.get(14)?,
                        row.get(15)?,
                        row.get(16)?,
                    ]),
                };
                ai.normalize();
                Ok(Config {
                    appearance,
                    color_theme,
                    filename_template,
                    show_dock_icon,
                    experimental_oneocr,
                    experimental_ocr_before_ai,
                    capture_history: row.get(0)?,
                    max_entries: row.get(1)?,
                    retention_days: row.get(2)?,
                    shortcuts: [
                        legacy_shortcut(row.get(3)?, ["Alt+Shift+V", "Ctrl+Alt+V", "Ctrl+Shift+V"]),
                        legacy_shortcut(row.get(4)?, ["Alt+Shift+S", "Ctrl+Alt+S", "F1"]),
                        toggle_pins_shortcut.clone(),
                    ],
                    export_directory: row.get::<_, Option<String>>(5)?.map(PathBuf::from),
                    export_format: match row.get::<_, String>(6)?.as_str() {
                        "jpg" => crate::model::ExportFormat::Jpeg,
                        _ => crate::model::ExportFormat::Png,
                    },
                    screenshot_history: row.get(7)?,
                    ai,
                })
            },
        )?)
    }

    pub fn set_config(&mut self, config: Config) -> Result<()> {
        let transaction = self.conn.transaction()?;
        transaction.execute(
            "UPDATE preferences SET enabled=?1,max_entries=?2,retention_days=?3 WHERE singleton=1",
            params![
                config.capture_history,
                config.max_entries.clamp(1, 500),
                config.retention_days.min(365)
            ],
        )?;
        transaction.execute(
            "UPDATE ui_preferences SET appearance=?1 WHERE singleton=1",
            params![config.appearance.sql()],
        )?;
        transaction.execute(
            "UPDATE extra_preferences SET color_theme=?1,filename_template=?2,toggle_pins_shortcut=?3,show_dock_icon=?4,experimental_oneocr=?5,experimental_ocr_before_ai=?6 WHERE singleton=1",
            params![
                config.color_theme.sql(),
                config.filename_template,
                config.shortcuts[2],
                config.show_dock_icon,
                config.experimental_oneocr,
                config.experimental_ocr_before_ai,
            ],
        )?;
        transaction.execute(
            "UPDATE shortcuts SET history=?1,capture=?2 WHERE singleton=1",
            params![config.shortcuts[0], config.shortcuts[1]],
        )?;
        transaction.execute(
            "UPDATE screenshot_preferences SET directory=?1,format=?2,record_history=?3 WHERE singleton=1",
            params![
                config.export_directory.as_deref().map(Path::to_string_lossy),
                config.export_format.extension(),
                config.screenshot_history,
            ],
        )?;
        transaction.execute(
            "UPDATE ai_settings SET provider=?1,endpoint=?2,model=?3 WHERE singleton=1",
            params![config.ai.provider, config.ai.endpoint, config.ai.model],
        )?;
        let ai = &config.ai;
        let [
            translation,
            extraction,
            summary,
            image_ocr,
            image_extraction,
        ] = ai.prompts.as_ref();
        transaction.execute(
            "UPDATE ai_processing SET vision_model=?1,translation=?2,extraction=?3,summary=?4,
             image_ocr=?5,image_extraction=?6 WHERE singleton=1",
            params![
                ai.vision_model,
                translation,
                extraction,
                summary,
                image_ocr,
                image_extraction
            ],
        )?;
        for (image, params) in ai.generation.iter().enumerate() {
            transaction.execute(
                "INSERT OR REPLACE INTO ai_generation(image,thinking,max_tokens,timeout_secs,temperature,top_p)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![image != 0, params.thinking.key(), params.max_tokens, params.timeout_secs,
                        params.temperature, params.top_p],
            )?;
        }
        Self::prune_recent(&transaction, now_ms())?;
        transaction.commit()?;
        Ok(())
    }

    pub fn record_usage(&self, row: Usage) -> Result<()> {
        self.conn.execute(
            "INSERT INTO token_usage(created_ms,task,model,input,output,total,cache_read,cache_write,reasoning,duration_ms,limited)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![row.at, row.action as i32, row.model, row.counts.input, row.counts.output,
                row.counts.total, row.cache_read, row.cache_write, row.reasoning, row.duration_ms, row.limited],
        )?;
        Ok(())
    }

    pub fn usage_page(&self, filter: Filter) -> Result<Page> {
        let since: i64 = if filter.days == 0 {
            0
        } else {
            self.conn.query_row(
                "SELECT unixepoch('now','localtime','start of day',?1,'utc') * 1000",
                [format!("-{} days", filter.days - 1)],
                |r| r.get(0),
            )?
        };
        let (totals, requests, missing) = self.conn.query_row(
            "SELECT sum(input), sum(output), sum(total), count(*), count(*)-count(total)
             FROM token_usage WHERE created_ms>=?1",
            [since],
            |r| {
                Ok((
                    Counts {
                        input: r.get(0)?,
                        output: r.get(1)?,
                        total: r.get(2)?,
                    },
                    r.get::<_, i64>(3)? as usize,
                    r.get::<_, i64>(4)? as usize,
                ))
            },
        )?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT created_ms,task,model,input,output,total,cache_read,cache_write,reasoning,duration_ms,limited
             FROM token_usage WHERE created_ms>=?1 ORDER BY created_ms DESC,id DESC LIMIT ?2 OFFSET ?3"
        )?;
        let entries = stmt
            .query_map(
                params![since, PAGE_LEN as i64, (filter.page * PAGE_LEN) as i64],
                |r| {
                    let task: i32 = r.get(1)?;
                    Ok(Usage {
                        at: r.get(0)?,
                        action: crate::model::AiAction::from_usage_code(task)
                            .ok_or(rusqlite::Error::IntegralValueOutOfRange(1, task.into()))?,
                        model: r.get(2)?,
                        counts: Counts {
                            input: r.get(3)?,
                            output: r.get(4)?,
                            total: r.get(5)?,
                        },
                        cache_read: r.get(6)?,
                        cache_write: r.get(7)?,
                        reasoning: r.get(8)?,
                        duration_ms: r.get(9)?,
                        limited: r.get(10)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Page {
            filter,
            totals,
            requests,
            missing,
            entries,
        })
    }

    pub fn insert(&mut self, snapshot: &Snapshot) -> Result<i64> {
        let bytes = snapshot.bytes();
        if snapshot.items.is_empty() || bytes == 0 || bytes > MAX_CLIP_BYTES {
            bail!("剪贴板内容为空或超出单条记录上限");
        }
        let digest = snapshot.digest();
        let now = now_ms();
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM history WHERE digest=?1", [&digest], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
        {
            let transaction = self.conn.transaction()?;
            transaction.execute(
                "UPDATE history SET copied_at=?2,recent=1,source=COALESCE(?3,source),
                 source_inferred=CASE WHEN ?3 IS NULL THEN source_inferred ELSE ?4 END WHERE id=?1",
                params![id, now, snapshot.source, snapshot.source_inferred],
            )?;
            Self::prune_recent(&transaction, now)?;
            transaction.commit()?;
            return Ok(id);
        }

        let prepared = Prepared::from_snapshot(snapshot);
        let thumbnail_bytes = prepared.thumbnail.as_ref().map_or(0, Vec::len);
        let total_bytes = (bytes + thumbnail_bytes) as i64;
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = transaction
            .query_row("SELECT id FROM history WHERE digest=?1", [&digest], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
        {
            transaction.execute(
                "UPDATE history SET copied_at=?2,recent=1 WHERE id=?1",
                params![id, now],
            )?;
            Self::prune_recent(&transaction, now)?;
            transaction.commit()?;
            return Ok(id);
        }

        transaction.execute(
            "INSERT INTO history(digest,copied_at,kind,title,preview,searchable,characters,file_count,width,height,source,source_inferred,size)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![digest, now, prepared.kind.sql(), prepared.title, prepared.text_preview,
                prepared.searchable, prepared.characters as i64, prepared.file_count as i64,
                prepared.dimensions.map(|(w,_)|w), prepared.dimensions.map(|(_,h)|h),
                snapshot.source, snapshot.source_inferred, total_bytes],
        )?;
        let id = transaction.last_insert_rowid();
        Self::prune_recent(&transaction, now)?;
        let size: i64 = transaction.query_row(
            "SELECT size FROM storage_size WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        let mut excess = size - STORAGE_BUDGET;
        if excess > 0 {
            let mut candidates = transaction.prepare(
                "SELECT id,size FROM history WHERE id<>?1 AND favorite=0 AND trim(note)='' AND NOT EXISTS
                 (SELECT 1 FROM collection_item WHERE history_id=history.id)
                 ORDER BY copied_at,id",
            )?;
            let mut evict = Vec::new();
            let mut rows = candidates.query([id])?;
            while excess > 0 {
                let Some(row) = rows.next()? else {
                    bail!("分组内容已接近本地容量上限，暂时无法保存新记录")
                };
                excess -= row.get::<_, i64>(1)?;
                evict.push(row.get::<_, i64>(0)?);
            }
            drop(rows);
            drop(candidates);
            for evicted in evict {
                transaction.execute("DELETE FROM history WHERE id=?1", [evicted])?;
            }
        }
        for (item, parts) in snapshot.items.iter().enumerate() {
            for (ordinal, part) in parts.iter().enumerate() {
                let (payload, asset) = if part.data.len() >= EXTERNAL_ASSET_MIN {
                    let name = blake3::hash(&part.data).to_hex().to_string();
                    write_asset(&self.assets, &name, &part.data)?;
                    (None, Some(name))
                } else {
                    (Some(part.data.as_slice()), None)
                };
                transaction.execute(
                    "INSERT INTO representation VALUES(?1,?2,?3,?4,?5,?6)",
                    params![id, item as i64, ordinal as i64, part.format, payload, asset],
                )?;
            }
        }
        if let Some(thumbnail) = prepared.thumbnail {
            transaction.execute(
                "INSERT INTO thumbnail VALUES(?1,?2)",
                params![id, thumbnail],
            )?;
        }
        transaction.commit()?;
        Ok(id)
    }

    fn prune_recent(conn: &Connection, now: i64) -> Result<()> {
        conn.execute(
            "UPDATE history SET recent=0 WHERE recent=1 AND favorite=0 AND trim(note)='' AND copied_at < ?1
               AND (SELECT retention_days FROM preferences WHERE singleton=1)>0",
            [now - i64::from(conn.query_row(
                "SELECT retention_days FROM preferences WHERE singleton=1",
                [],
                |row| row.get::<_, u32>(0),
            )?) * DAILY_MS],
        )?;
        conn.execute(
            "UPDATE history SET recent=0 WHERE id IN
             (SELECT id FROM history WHERE recent=1 AND favorite=0 AND trim(note)='' ORDER BY copied_at DESC,id DESC
              LIMIT -1 OFFSET (SELECT max_entries FROM preferences WHERE singleton=1))",
            [],
        )?;
        conn.execute(
            "DELETE FROM history WHERE recent=0 AND favorite=0 AND trim(note)='' AND NOT EXISTS
             (SELECT 1 FROM collection_item WHERE history_id=history.id)",
            [],
        )?;
        Ok(())
    }

    pub fn maintain(&mut self) -> Result<()> {
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM collection WHERE removed_at <= ?1",
            [now_ms() - UNDO_MS],
        )?;
        Self::prune_recent(&transaction, now_ms())?;
        transaction.commit()?;

        // Only collect assets that are unreferenced in committed history.
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for entry in fs::read_dir(&self.assets)?.filter_map(Result::ok) {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let valid_asset = name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit());
            let stale_temp = name.ends_with(".part")
                && entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age >= Duration::from_secs(60));
            if !valid_asset && !stale_temp {
                continue;
            }
            let used = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM representation WHERE asset=?1)",
                [name],
                |row| row.get::<_, bool>(0),
            )?;
            if !used {
                match fs::remove_file(entry.path()) {
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    result => result?,
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn categories(&self) -> Result<Vec<Category>> {
        let mut categories = CATEGORIES
            .into_iter()
            .map(|(id, label)| Category {
                id: id.into(),
                label: label.into(),
                builtin: true,
            })
            .collect::<Vec<_>>();
        let mut statement = self
            .conn
            .prepare("SELECT id,name FROM collection WHERE removed_at IS NULL ORDER BY id")?;
        for row in statement.query_map([], |row| {
            Ok(Category {
                id: format!("g-{}", row.get::<_, i64>(0)?),
                label: row.get(1)?,
                builtin: false,
            })
        })? {
            categories.push(row?);
        }
        let mut order = self
            .conn
            .prepare("SELECT category_id FROM category_order ORDER BY position")?;
        let ordered = order
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        categories.sort_by_key(|category| {
            ordered
                .iter()
                .position(|id| id == &category.id)
                .unwrap_or(usize::MAX)
        });
        Ok(categories)
    }

    pub fn add_category(&self, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 24 {
            bail!("分组名称需包含 1 至 24 个字符");
        }
        if self
            .categories()?
            .iter()
            .any(|category| category.label.to_lowercase() == name.to_lowercase())
        {
            bail!("这个分组名称已存在");
        }
        self.conn
            .execute("INSERT INTO collection(name) VALUES(?1)", [name])?;
        Ok(format!("g-{}", self.conn.last_insert_rowid()))
    }

    pub fn sort_categories(&mut self, order: &[String]) -> Result<()> {
        let current = self.categories()?;
        if order.len() != current.len()
            || current
                .iter()
                .any(|category| order.iter().filter(|id| *id == &category.id).count() != 1)
        {
            bail!("标签列表有变化，请重新排序");
        }
        let transaction = self.conn.transaction()?;
        transaction.execute("DELETE FROM category_order", [])?;
        for (position, id) in order.iter().enumerate() {
            transaction.execute(
                "INSERT INTO category_order VALUES(?1,?2)",
                params![id, position as i64],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn remove_category(&self, category: &str) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE collection SET removed_at=?2 WHERE id=?1 AND removed_at IS NULL",
            params![group_id(category)?, now_ms()],
        )?;
        if changed == 0 {
            bail!("这个分组已删除");
        }
        Ok(())
    }

    pub fn undo_category(&self, category: &str) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE collection SET removed_at=NULL WHERE id=?1 AND removed_at>?2",
            params![group_id(category)?, now_ms() - UNDO_MS],
        )?;
        if changed == 0 {
            bail!("撤销时间已结束");
        }
        Ok(())
    }

    pub fn assign(&self, category: &str, id: i64) -> Result<()> {
        let group = group_id(category)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO collection_item SELECT id,?2 FROM collection WHERE id=?1 AND removed_at IS NULL",
            params![group,id],
        )?;
        Ok(())
    }

    pub fn unassign(&self, category: &str, id: i64) -> Result<()> {
        let group = group_id(category)?;
        self.conn.execute(
            "DELETE FROM collection_item WHERE collection_id=?1 AND history_id=?2",
            params![group, id],
        )?;
        Ok(())
    }

    pub fn update_text(
        &mut self,
        id: i64,
        text: &str,
        replace_conflict: bool,
    ) -> Result<UpdateTextOutcome> {
        if text.is_empty() {
            bail!("内容不能为空");
        }
        let snapshot = Snapshot::local(crate::model::TEXT, text.as_bytes().to_vec());
        let bytes = snapshot.bytes();
        if bytes > MAX_CLIP_BYTES {
            bail!("内容超出单条记录上限");
        }
        let digest = snapshot.digest();
        let prepared = Prepared::from_snapshot(&snapshot);
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let conflict: Option<(i64, bool, bool, bool)> = transaction
            .query_row(
                "SELECT id, favorite<>0, trim(note)<>'',
                        EXISTS(SELECT 1 FROM collection_item WHERE history_id=history.id)
                 FROM history WHERE digest=?1 AND id<>?2",
                params![digest, id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let mut merged_unprotected = false;
        let mut merged_protected = false;
        if let Some((conflict_id, fav, has_note, in_group)) = conflict {
            let protected = fav || has_note || in_group;
            if protected && !replace_conflict {
                return Ok(UpdateTextOutcome::Conflict {
                    favorite: fav,
                    has_note,
                    in_group,
                });
            }
            transaction.execute("DELETE FROM history WHERE id=?1", [conflict_id])?;
            if protected {
                merged_protected = true;
            } else {
                merged_unprotected = true;
            }
        }
        transaction.execute(
            "UPDATE history
             SET digest=?2, kind='text', title=?3, preview=?4, searchable=?5,
                 characters=?6, file_count=0, width=NULL, height=NULL, size=?7
             WHERE id=?1",
            params![
                id,
                digest,
                prepared.title,
                prepared.text_preview,
                prepared.searchable,
                prepared.characters as i64,
                bytes as i64
            ],
        )?;
        transaction.execute("DELETE FROM representation WHERE history_id=?1", [id])?;
        transaction.execute("DELETE FROM thumbnail WHERE history_id=?1", [id])?;
        let part = &snapshot.items[0][0];
        let (payload, asset) = if part.data.len() >= EXTERNAL_ASSET_MIN {
            let name = blake3::hash(&part.data).to_hex().to_string();
            write_asset(&self.assets, &name, &part.data)?;
            (None, Some(name))
        } else {
            (Some(part.data.as_slice()), None)
        };
        transaction.execute(
            "INSERT INTO representation VALUES(?1,0,0,?2,?3,?4)",
            params![id, part.format, payload, asset],
        )?;
        transaction.commit()?;
        Ok(UpdateTextOutcome::Updated {
            merged_unprotected,
            merged_protected,
        })
    }

    pub fn promote(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE history SET copied_at=?2, recent=1 WHERE id=?1",
            params![id, now_ms()],
        )?;
        Ok(())
    }

    pub fn favorite(&self, id: i64, enabled: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE history SET favorite=?2 WHERE id=?1",
            params![id, enabled],
        )?;
        Ok(())
    }

    pub fn set_note(&self, id: i64, note: &str) -> Result<()> {
        let trimmed = note.trim();
        let bounded: String = trimmed.chars().take(1_000).collect();
        self.conn.execute(
            "UPDATE history SET note=?2, recent=CASE WHEN trim(?2)<>'' THEN 1 ELSE recent END WHERE id=?1",
            params![id, bounded],
        )?;
        Ok(())
    }

    pub fn page(
        &self,
        category: &str,
        query: &str,
        before: Option<(i64, i64)>,
    ) -> Result<Vec<Entry>> {
        let (time, id) = before.unwrap_or((i64::MAX, i64::MAX));
        let end = query.floor_char_boundary(query.len().min(SEARCH_BYTES));
        let raw_query = query[..end].trim().to_lowercase();
        let terms: Vec<String> = raw_query
            .split_whitespace()
            .take(6)
            .map(|t| {
                let stripped = t.trim_start_matches('#');
                if stripped.is_empty() {
                    t.to_owned()
                } else {
                    stripped.to_owned()
                }
            })
            .collect();
        let t = |idx: usize| terms.get(idx).cloned().unwrap_or_default();
        let group = group_id(category).ok();
        let mut statement = self.conn.prepare_cached(
            "SELECT h.id,h.copied_at,h.kind,h.title,h.preview,h.source,h.source_inferred,
              h.characters,h.file_count,h.width,h.height,h.favorite,
              EXISTS(SELECT 1 FROM thumbnail WHERE history_id=h.id),h.note
             FROM history h
             WHERE (h.copied_at,h.id)<(?1,?2)
               AND ((?4 IS NULL AND h.recent=1 AND (?3='all' OR (?3='star' AND favorite=1) OR h.kind=?3))
                 OR (?4 IS NOT NULL AND EXISTS(SELECT 1 FROM collection_item
                     WHERE collection_id=?4 AND history_id=h.id)))
               AND (?5='' OR instr(lower(h.note),?5)>0 OR instr(lower(h.searchable),?5)>0 OR instr(lower(COALESCE(h.source,'')),?5)>0 OR instr(lower(h.title),?5)>0)
               AND (?6='' OR instr(lower(h.note),?6)>0 OR instr(lower(h.searchable),?6)>0 OR instr(lower(COALESCE(h.source,'')),?6)>0 OR instr(lower(h.title),?6)>0)
               AND (?7='' OR instr(lower(h.note),?7)>0 OR instr(lower(h.searchable),?7)>0 OR instr(lower(COALESCE(h.source,'')),?7)>0 OR instr(lower(h.title),?7)>0)
               AND (?8='' OR instr(lower(h.note),?8)>0 OR instr(lower(h.searchable),?8)>0 OR instr(lower(COALESCE(h.source,'')),?8)>0 OR instr(lower(h.title),?8)>0)
               AND (?9='' OR instr(lower(h.note),?9)>0 OR instr(lower(h.searchable),?9)>0 OR instr(lower(COALESCE(h.source,'')),?9)>0 OR instr(lower(h.title),?9)>0)
               AND (?10='' OR instr(lower(h.note),?10)>0 OR instr(lower(h.searchable),?10)>0 OR instr(lower(COALESCE(h.source,'')),?10)>0 OR instr(lower(h.title),?10)>0)
             ORDER BY h.copied_at DESC,h.id DESC LIMIT ?11",
        )?;
        let rows = statement.query_map(
            params![
                time,
                id,
                category,
                group,
                t(0),
                t(1),
                t(2),
                t(3),
                t(4),
                t(5),
                PAGE_SIZE as i64
            ],
            |row| {
                let kind = Kind::from_sql(&row.get::<_, String>(2)?);
                let metric = match kind {
                    Kind::Text => format!("{} 字符", row.get::<_, i64>(7)?),
                    Kind::Files => format!("{} 个引用", row.get::<_, i64>(8)?),
                    Kind::Image => row
                        .get::<_, Option<u32>>(9)?
                        .zip(row.get::<_, Option<u32>>(10)?)
                        .map_or_else(|| "原始图片".into(), |(w, h)| format!("{w} × {h}")),
                };
                Ok(Entry {
                    id: row.get(0)?,
                    copied_at: row.get(1)?,
                    kind,
                    title: row.get(3)?,
                    preview: row.get(4)?,
                    note: row.get(13)?,
                    source: row.get(5)?,
                    source_inferred: row.get(6)?,
                    metric,
                    favorite: row.get(11)?,
                    has_thumbnail: row.get(12)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT png FROM thumbnail WHERE history_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn load(&self, id: i64) -> Result<Snapshot> {
        let (source, source_inferred) = self.conn.query_row(
            "SELECT source,source_inferred FROM history WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut snapshot = Snapshot {
            items: Vec::new(),
            source,
            source_inferred,
        };
        let mut statement = self.conn.prepare(
            "SELECT item,format,payload,asset FROM representation WHERE history_id=?1 ORDER BY item,ordinal",
        )?;
        let mut rows = statement.query([id])?;
        while let Some(row) = rows.next()? {
            let item = usize::try_from(row.get::<_, i64>(0)?)?;
            let format = row.get(1)?;
            let payload: Option<Vec<u8>> = row.get(2)?;
            let asset: Option<String> = row.get(3)?;
            let data = match (payload, asset) {
                (Some(bytes), None) => bytes,
                (None, Some(name))
                    if name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
                {
                    fs::read(self.assets.join(name)).context("读取历史内容文件")?
                }
                _ => bail!("历史内容引用无效"),
            };
            if item == snapshot.items.len() {
                snapshot.items.push(Vec::new());
            }
            snapshot
                .items
                .get_mut(item)
                .context("历史内容顺序无效")?
                .push(Representation { format, data });
        }
        if snapshot.items.is_empty() {
            bail!("这条历史没有可取回的内容");
        }
        Ok(snapshot)
    }
}

fn legacy_shortcut(value: String, choices: [&str; 3]) -> String {
    match value.as_str() {
        "0" => choices[0].into(),
        "1" => choices[1].into(),
        "2" => choices[2].into(),
        _ => value,
    }
}

fn group_id(category: &str) -> Result<i64> {
    let id = category
        .strip_prefix("g-")
        .context("请选择自定义分组")?
        .parse::<i64>()?;
    if id < 1 {
        bail!("分组编号无效");
    }
    Ok(id)
}

fn write_asset(root: &Path, name: &str, data: &[u8]) -> Result<()> {
    let destination = root.join(name);
    if destination.try_exists()? {
        return Ok(());
    }
    let temporary = root.join(format!("{name}-{}.part", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temporary)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HTML, TEXT};

    #[test]
    fn usage_pages_keep_unknown_counts_separate_and_survive_restart() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path())?;
        let mut row = Usage {
            at: now_ms() - DAILY_MS * 45,
            action: crate::model::AiAction::VisionOcr,
            model: "vision".into(),
            counts: Counts::default(),
            cache_read: None,
            cache_write: None,
            reasoning: None,
            duration_ms: Some(1234),
            limited: false,
        };
        store.record_usage(row.clone())?;
        row.at = now_ms();
        store.record_usage(row.clone())?;
        row.counts = Counts {
            input: Some(120),
            output: Some(40),
            total: Some(160),
        };
        row.cache_read = Some(100);
        row.reasoning = Some(20);
        for _ in 0..PAGE_LEN {
            store.record_usage(row.clone())?;
        }
        drop(store);
        let store = Store::open(tmp.path())?;
        let page = store.usage_page(Filter { days: 1, page: 0 })?;
        assert_eq!((page.requests, page.missing), (PAGE_LEN + 1, 1));
        assert_eq!(page.totals.total, Some(160 * PAGE_LEN as i64));
        assert_eq!(page.entries[0].cache_read, Some(100));
        assert_eq!(page.entries[0].reasoning, Some(20));
        let older = store.usage_page(Filter { days: 0, page: 1 })?;
        assert_eq!((older.requests, older.missing), (PAGE_LEN + 2, 2));
        assert_eq!(older.entries.len(), 2);
        assert_eq!(older.entries[0].counts, Counts::default());
        assert_eq!(crate::usage::format_count(None), "—");
        assert_eq!(crate::usage::format_count(Some(0)), "0");
        assert_eq!(crate::usage::format_count(Some(1000001)), "1,000,001");
        Ok(())
    }

    #[test]
    fn existing_ai_settings_keep_prompts_and_route_images_only_to_vision() -> Result<()> {
        use crate::model::AiAction::*;
        let directory = tempfile::tempdir()?;
        let db = Connection::open(directory.path().join("history.sqlite3"))?;
        db.execute_batch(
            "CREATE TABLE ai_settings(singleton INTEGER PRIMARY KEY, provider TEXT,
            endpoint TEXT, model TEXT);
            INSERT INTO ai_settings VALUES(1,'自定义','https://example.org/v1','text-only');",
        )?;
        drop(db);
        let mut store = Store::open(directory.path())?;
        let mut config = store.config()?;
        let ai = &mut config.ai;
        assert_eq!(ai.text_model(), "text-only");
        assert_eq!(ai.endpoint, "https://example.org/v1");
        assert!(ai.vision_model.is_empty());
        assert_eq!(
            ai.actions(true).collect::<Vec<_>>(),
            [VisionOcr, VisionTranslate, VisionExtract, VisionSummarize]
        );
        ai.vision_model = "vision".into();
        for task in [VisionTranslate, VisionSummarize] {
            assert_eq!(
                crate::model::AiAction::from_usage_code(task as i32),
                Some(task)
            );
        }
        assert_eq!(
            ai.actions(false).collect::<Vec<_>>(),
            [Translate, Extract, Summarize]
        );
        for task in crate::model::AiAction::EDITABLE {
            *ai.prompt_mut(task) = format!("{}\n只输出结果", task.name());
        }
        *ai.prompt_mut(Translate) = "  ".into();
        ai.model.clear();
        ai.normalize();
        assert_eq!(ai.text_model(), "vision");
        assert_eq!(ai.prompt_mut(Translate), Translate.default_prompt());
        store.set_config(config.clone())?;
        drop(store);
        assert_eq!(Store::open(directory.path())?.config()?, config);
        Ok(())
    }

    #[test]
    fn migrates_shortcut_presets_and_persists_explicit_export_defaults() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        store
            .conn
            .execute("UPDATE shortcuts SET history=1,capture=2", [])?;
        let mut config = store.config()?;
        assert_eq!(config.shortcuts, ["Ctrl+Alt+V", "F1", ""]);
        assert_eq!(config.export_directory, None);
        assert!(!config.screenshot_history);
        config.shortcuts[0] = "Super+Alt+J".into();
        config.ai.model = "test-id".into();
        config.ai.generation[0].max_tokens = 8192;
        config.ai.generation[0].temperature = Some(0);
        config.ai.generation[1].thinking = Thinking::Low;
        config.ai.generation[1].timeout_secs = 120;
        config.ai.generation[1].top_p = Some(95);
        config.export_format = crate::model::ExportFormat::Jpeg;
        config.export_directory = Some(directory.path().to_owned());
        store.set_config(config.clone())?;
        drop(store);
        assert_eq!(Store::open(directory.path())?.config()?, config);
        Ok(())
    }

    fn text(value: &str) -> Snapshot {
        Snapshot {
            items: vec![vec![Representation {
                format: TEXT.into(),
                data: value.as_bytes().to_vec(),
            }]],
            ..Snapshot::default()
        }
    }

    #[test]
    fn group_retains_original_formats_after_history_cap() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path())?;
        store.set_config(Config {
            max_entries: 1,
            ..Config::default()
        })?;
        let group = store.add_category("参考资料")?;
        let mut clip = text("中e\u{301}");
        let mut html = b"<strong>format</strong>".to_vec();
        html.resize(EXTERNAL_ASSET_MIN, b' ');
        clip.items[0].push(Representation {
            format: HTML.into(),
            data: html,
        });
        let first = store.insert(&clip)?;
        assert_eq!(store.insert(&clip)?, first);
        assert_eq!(store.page("all", "", None)?[0].metric, "2 字符");
        store.assign(&group, first)?;
        store.insert(&text("后来复制的内容"))?;
        store.maintain()?;
        assert_eq!(store.page("all", "", None)?.len(), 1);
        assert!(store.page("all", "中", None)?.is_empty());
        assert_eq!(store.page(&group, "中", None)?[0].id, first);
        assert_eq!(store.load(first)?.digest(), clip.digest());

        let mut order: Vec<_> = store.categories()?.into_iter().map(|tab| tab.id).collect();
        order.rotate_right(1);
        store.sort_categories(&order)?;
        store.remove_category(&group)?;
        assert!(store.remove_category("all").is_err());
        store.undo_category(&group)?;
        drop(store);
        let store = Store::open(root.path())?;
        assert_eq!(store.categories()?[0].id, group);
        assert_eq!(store.load(first)?.digest(), clip.digest());
        Ok(())
    }

    #[test]
    fn paging_is_stable_when_clip_times_match() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path())?;
        for index in 0..(PAGE_SIZE + 3) {
            store.insert(&text(&format!("测试 {index}")))?;
        }
        store.conn.execute("UPDATE history SET copied_at=1", [])?;
        let first = store.page("text", "测试", None)?;
        assert_eq!(first.len(), PAGE_SIZE);
        let cursor = first.last().unwrap();
        let next = store.page("text", "测试", Some((cursor.copied_at, cursor.id)))?;
        assert_eq!( next.len(), 3);
        assert!(next.iter().all(|entry| entry.id < cursor.id));
        Ok(())
    }

    #[test]
    fn notes_parse_tags_search_pure_value_and_survive_recopy_and_cap() -> Result<()> {
        let (tags, summary) =
            crate::model::parse_note_display("#预发#MySQL #跳板机, root密码\n需先连总部 VPN（C# 服务）");
        assert_eq!(tags, vec!["预发", "MySQL", "跳板机"]);
        assert_eq!(summary, "root密码 需先连总部 VPN（C# 服务）");

        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path())?;
        store.set_config(Config {
            max_entries: 1,
            ..Config::default()
        })?;
        let ip_clip = text("10.24.108.42");
        let ip_id = store.insert(&ip_clip)?;
        store.set_note(ip_id, "#预发 #MySQL 跳板机只读节点\n端口 3307")?;

        // Multi-term cross-search matches `#tag`, plain note words, and raw IP content simultaneously,
        // while loaded snapshot remains pure original IP text.
        assert_eq!(store.page("all", "预发", None)?.len(), 1);
        assert_eq!(store.page("all", "#mysql 108.42", None)?.len(), 1);
        assert_eq!(store.page("all", "3307 跳板机", None)?.len(), 1);
        assert_eq!(store.load(ip_id)?.plain_text(), "10.24.108.42");

        // Re-copying the exact same content promotes it without wiping the note.
        assert_eq!(store.insert(&ip_clip)?, ip_id);
        assert_eq!(
            store.page("all", "跳板机", None)?[0].note,
            "#预发 #MySQL 跳板机只读节点\n端口 3307"
        );

        // Inserting multiple newer temporary clips beyond `max_entries = 1` prunes un-noted clips
        // while automatically exempting the noted clip!
        let temp1 = store.insert(&text("临时复制 1"))?;
        let _temp2 = store.insert(&text("临时复制 2"))?;
        store.maintain()?;
        assert!(store.page("all", "临时复制 1", None)?.is_empty());
        let _ = temp1;
        let survived = store.page("all", "预发", None)?;
        assert_eq!(survived.len(), 1);
        assert_eq!(survived[0].id, ip_id);
        Ok(())
    }

    #[test]
    fn unassign_and_update_text_handle_conflicts_cleanly() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path())?;
        let group = store.add_category("服务器")?;

        let a = store.insert(&text("ssh root@10.0.0.1"))?;
        let b_plain = store.insert(&text("ssh root@10.0.0.2"))?;
        store.assign(&group, a)?;
        store.set_note(a, "#预发 登录命令")?;

        // Unassign removes membership without deleting history; re-assign restores it.
        store.unassign(&group, a)?;
        assert!(store.page(&group, "", None)?.is_empty());
        assert_eq!(store.load(a)?.plain_text(), "ssh root@10.0.0.1");
        store.assign(&group, a)?;
        assert_eq!(store.page(&group, "", None)?.len(), 1);

        // Editing A to match unprotected B automatically deletes B and preserves A's id/group/note.
        assert_eq!(
            store.update_text(a, "ssh root@10.0.0.2", false)?,
            UpdateTextOutcome::Updated {
                merged_unprotected: true,
                merged_protected: false,
            }
        );
        assert!(store.load(b_plain).is_err());
        assert_eq!(store.load(a)?.plain_text(), "ssh root@10.0.0.2");
        assert_eq!(store.page(&group, "预发", None)?[0].id, a);

        // Editing A to match protected C returns Conflict until replace_conflict=true.
        let c_fav = store.insert(&text("ssh root@10.0.0.3"))?;
        store.favorite(c_fav, true)?;
        assert_eq!(
            store.update_text(a, "ssh root@10.0.0.3", false)?,
            UpdateTextOutcome::Conflict {
                favorite: true,
                has_note: false,
                in_group: false,
            }
        );
        assert_eq!(
            store.update_text(a, "ssh root@10.0.0.3", true)?,
            UpdateTextOutcome::Updated {
                merged_unprotected: false,
                merged_protected: true,
            }
        );
        assert!(store.load(c_fav).is_err());
        assert_eq!(store.load(a)?.plain_text(), "ssh root@10.0.0.3");
        Ok(())
    }
}
