use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use eframe::egui::{ColorImage, Context};

use crate::{
    clipboard::Clipboard,
    model::{AiAction, Category, Config, Entry, ExportFormat, Snapshot, decode_image},
    screenshot,
    store::Store,
};

pub enum Job {
    Page {
        ticket: u64,
        category: String,
        query: String,
        before: Option<(i64, i64)>,
    },
    Record(Snapshot),
    Restore(i64),
    #[cfg(windows)]
    Paste(i64, Instant),
    Pin(i64),
    Assistant(i64, AiAction),
    RecordUsage(crate::usage::Usage),
    Usage(crate::usage::Filter),
    Source(String),
    Thumbnail(i64),
    Configure(Config, u64),
    Add(String),
    Delete(String),
    Undo(String),
    Reorder(Vec<String>),
    Assign(String, i64),
    Unassign(String, i64),
    Favorite(i64, bool),
    Note(i64, String),
    LoadForEdit(i64),
    UpdateText(i64, String, bool),
}

pub enum Event {
    Setup(Config, Vec<Category>),
    Categories(Vec<Category>),
    Page {
        ticket: u64,
        appended: bool,
        entries: Vec<Entry>,
    },
    Configured(Config, u64),
    Changed,
    LoadedForEdit(i64, String),
    TextUpdated {
        id: i64,
        merged_unprotected: bool,
        merged_protected: bool,
    },
    TextConflict {
        id: i64,
        favorite: bool,
        has_note: bool,
        in_group: bool,
    },
    Restore(Snapshot),
    #[cfg(windows)]
    Paste(Snapshot, Instant),
    Pin(Snapshot),
    Assistant(Snapshot, AiAction),
    UsageChanged,
    Usage(crate::usage::Page),
    UsageError(String),
    Source(String, Option<ColorImage>),
    Exported(PathBuf, Option<Snapshot>),
    Thumb(i64, Option<ColorImage>),
    CaptureError(String),
    ClipboardStatus(Option<String>),
    Error(String),
}

pub struct Worker {
    pub tx: Sender<Job>,
    pub rx: Receiver<Event>,
    events: Sender<Event>,
}

impl Worker {
    pub fn start(root: PathBuf, ctx: Context) -> Result<Self> {
        let (tx, jobs) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let output = events.clone();
        std::thread::Builder::new()
            .name("zheye-store".into())
            .spawn(move || {
                if let Err(error) = run(root, jobs, &output, &ctx, Clipboard::new()) {
                    publish(
                        &output,
                        &ctx,
                        Event::Error(format!("本地历史不可用：{error:#}")),
                    );
                }
            })?;
        Ok(Self { tx, rx, events })
    }

    pub fn export(
        &self,
        ctx: Context,
        snapshot: Snapshot,
        path: PathBuf,
        format: ExportFormat,
        history: bool,
    ) {
        let events = self.events.clone();
        std::thread::spawn(move || {
            let event = match screenshot::export(&snapshot, &path, format) {
                Ok(()) => Event::Exported(path, history.then_some(snapshot)),
                Err(error) => Event::CaptureError(format!("{error:#}")),
            };
            publish(&events, &ctx, event);
        });
    }
}

fn publish(events: &Sender<Event>, ctx: &Context, event: Event) {
    let _ = events.send(event);
    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
}

fn run(
    root: PathBuf,
    jobs: Receiver<Job>,
    events: &Sender<Event>,
    ctx: &Context,
    mut clipboard: Clipboard,
) -> Result<()> {
    let mut store = Store::open(&root)?;
    let mut monitoring = store.config()?.capture_history;
    publish(
        events,
        ctx,
        Event::Setup(store.config()?, store.categories()?),
    );
    let frequency = Duration::from_millis(260);
    let mut next_poll = Instant::now() + frequency;
    let mut status = None;
    let mut maintenance = Instant::now();
    loop {
        let wait = if monitoring {
            next_poll.saturating_duration_since(Instant::now())
        } else {
            Duration::from_secs(8)
        };
        match jobs.recv_timeout(wait) {
            Ok(job) => match handle(&mut store, job) {
                Ok(event) => {
                    if let Event::Configured(config, _) = &event
                        && config.capture_history != monitoring
                    {
                        monitoring = config.capture_history;
                        clipboard.reset_observation();
                        next_poll = Instant::now() + frequency;
                        if status.take().is_some() {
                            publish(events, ctx, Event::ClipboardStatus(None));
                        }
                    }
                    publish(events, ctx, event);
                }
                Err(error) => publish(events, ctx, Event::Error(format!("{error:#}"))),
            },
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if monitoring && Instant::now() >= next_poll {
            next_poll = Instant::now() + frequency;
            match clipboard.poll() {
                Ok(Some(snapshot)) => {
                    match store.insert(&snapshot) {
                        Ok(_) => publish(events, ctx, Event::Changed),
                        Err(error) => publish(events, ctx, Event::Error(error.to_string())),
                    }
                    if status.take().is_some() {
                        publish(events, ctx, Event::ClipboardStatus(None));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    let detail = error.to_string();
                    if status.as_ref() != Some(&detail) {
                        status = Some(detail.clone());
                        publish(events, ctx, Event::ClipboardStatus(Some(detail)));
                    }
                }
            }
        }
        if maintenance.elapsed() >= Duration::from_secs(30) {
            if let Err(error) = store.maintain() {
                publish(
                    events,
                    ctx,
                    Event::Error(format!("历史清理失败：{error:#}")),
                );
            }
            maintenance = Instant::now();
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::model::{Representation, TEXT};

    #[test]
    fn records_while_no_viewport_is_running() -> Result<()> {
        let dir = tempfile::tempdir()?;
        Store::open(dir.path())?.set_config(Config {
            capture_history: true,
            ..Config::default()
        })?;
        let name = format!("io.zheye.test.{}", dir.path().display());
        let mut writer = Clipboard::test_board(&name);
        let root = dir.path().to_path_buf();
        let (tx, jobs) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            run(
                root,
                jobs,
                &events,
                &Context::default(),
                Clipboard::test_board(&name),
            )
        });
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Event::Setup(..)
        ));

        let clip = Snapshot {
            items: vec![vec![Representation {
                format: TEXT.into(),
                data: "独立后台采集".as_bytes().to_vec(),
            }]],
            ..Snapshot::default()
        };
        writer.write_test_clip(&clip)?;
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Event::Changed
        ));
        let entries = Store::open(dir.path())?.page("all", "后台采集", None)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].preview, "独立后台采集");
        drop(tx);
        assert!(thread.join().is_ok_and(|outcome| outcome.is_ok()));
        writer.clear_test_clip();
        Ok(())
    }
}

fn restore(store: &mut Store, id: i64) -> Result<Snapshot> {
    let snapshot = store.load(id)?;
    for path in snapshot.paths() {
        if !path.is_some_and(|path| path.is_file() || path.is_dir()) {
            bail!("文件引用已失效，请重新复制原文件");
        }
    }
    store.promote(id)?;
    Ok(snapshot)
}

fn handle(store: &mut Store, job: Job) -> Result<Event> {
    Ok(match job {
        Job::Page {
            ticket,
            category,
            query,
            before,
        } => Event::Page {
            ticket,
            appended: before.is_some(),
            entries: store.page(&category, &query, before)?,
        },
        Job::Record(snapshot) => {
            store.insert(&snapshot)?;
            Event::Changed
        }
        #[cfg(windows)]
        Job::Paste(id, opened) => Event::Paste(restore(store, id)?, opened),
        Job::Restore(id) => Event::Restore(restore(store, id)?),
        Job::Pin(id) => {
            let snapshot = store.load(id)?;
            if snapshot.paths().any(|p| p.is_none_or(|p| !p.exists())) {
                bail!("文件引用已失效，请重新复制原文件")
            }
            Event::Pin(snapshot)
        }
        Job::Assistant(id, op) => Event::Assistant(store.load(id)?, op),
        Job::RecordUsage(row) => match store.record_usage(row) {
            Ok(()) => Event::UsageChanged,
            Err(error) => Event::UsageError(format!("用量记录写入失败：{error:#}")),
        },
        Job::Usage(filter) => match store.usage_page(filter) {
            Ok(page) => Event::Usage(page),
            Err(error) => Event::UsageError(format!("用量记录读取失败：{error:#}")),
        },
        Job::Source(source) => {
            let icon = crate::native_ui::source_icon(&source);
            Event::Source(source, icon)
        }
        Job::Thumbnail(id) => {
            let cached = store.thumbnail(id)?.and_then(|png| {
                let image = decode_image(&png).ok()?.into_rgba8();
                Some(ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ))
            });
            let thumb = cached.or_else(|| {
                let snapshot = store.load(id).ok()?;
                if let Some(path) = snapshot.paths().flatten().next()
                    && let Some(ext) = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                    && matches!(
                        ext.as_str(),
                        "png" | "jpg" | "jpeg" | "gif" | "tif" | "tiff" | "bmp" | "webp"
                    )
                    && let Ok(meta) = std::fs::metadata(&path)
                    && meta.is_file()
                    && meta.len() <= 32 * 1024 * 1024
                    && let Ok(bytes) = std::fs::read(&path)
                    && let Ok(img) = decode_image(&bytes)
                {
                    let scaled = img.thumbnail(468, 212).into_rgba8();
                    return Some(ColorImage::from_rgba_unmultiplied(
                        [scaled.width() as usize, scaled.height() as usize],
                        scaled.as_raw(),
                    ));
                }
                let image = snapshot.image_format()?;
                let decoded = decode_image(&image.data).ok()?;
                let scaled = decoded.thumbnail(468, 212).into_rgba8();
                Some(ColorImage::from_rgba_unmultiplied(
                    [scaled.width() as usize, scaled.height() as usize],
                    scaled.as_raw(),
                ))
            });
            Event::Thumb(id, thumb)
        }
        Job::Configure(config, revision) => {
            store.set_config(config)?;
            Event::Configured(store.config()?, revision)
        }
        Job::Add(name) => {
            store.add_category(&name)?;
            Event::Categories(store.categories()?)
        }
        Job::Delete(id) => {
            store.remove_category(&id)?;
            Event::Categories(store.categories()?)
        }
        Job::Undo(id) => {
            store.undo_category(&id)?;
            Event::Categories(store.categories()?)
        }
        Job::Reorder(order) => {
            store.sort_categories(&order)?;
            Event::Categories(store.categories()?)
        }
        Job::Assign(group, id) => {
            store.assign(&group, id)?;
            Event::Changed
        }
        Job::Unassign(group, id) => {
            store.unassign(&group, id)?;
            Event::Changed
        }
        Job::Favorite(id, enabled) => {
            store.favorite(id, enabled)?;
            Event::Changed
        }
        Job::Note(id, note) => {
            store.set_note(id, &note)?;
            Event::Changed
        }
        Job::LoadForEdit(id) => {
            let text = store.load(id)?.plain_text();
            Event::LoadedForEdit(id, text)
        }
        Job::UpdateText(id, text, replace_conflict) => {
            match store.update_text(id, &text, replace_conflict)? {
                crate::store::UpdateTextOutcome::Updated {
                    merged_unprotected,
                    merged_protected,
                } => Event::TextUpdated {
                    id,
                    merged_unprotected,
                    merged_protected,
                },
                crate::store::UpdateTextOutcome::Conflict {
                    favorite,
                    has_note,
                    in_group,
                } => Event::TextConflict {
                    id,
                    favorite,
                    has_note,
                    in_group,
                },
            }
        }
    })
}
