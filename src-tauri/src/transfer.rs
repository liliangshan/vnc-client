//! 上传和下载。拖进来的每个文件或文件夹是一个任务，最多同时进行两个。
//!
//! 内容先写到同目录的临时文件，传完再改名，中途断开不会留下看似完整的坏文件。

use std::{
    collections::{HashMap, HashSet},
    fs,
    future::Future,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, LazyLock, Mutex,
    },
    time::Duration,
};

use futures_util::{stream::FuturesUnordered, StreamExt};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::Semaphore,
    time::{interval, timeout},
};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

use crate::{
    error::{AppError, ErrorKind, Result},
    sftp::{is_safe_name, join, remote_error, remote_io_error, Connection, RemoteFiles},
};

const PART_SUFFIX: &str = ".vncpart";
const CONCURRENT_TASKS: usize = 2;
/// 文件夹里的小文件大部分时间在等网络往返，多传几个能明显加快。
const CONCURRENT_FILES: usize = 4;
/// 这么久没有任何进展就认为连接已经断了。
const STALL_LIMIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Upload,
    Download,
}

/// 目标位置已有同名文件时怎么办。“跳过”由界面处理，不会产生任务。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnConflict {
    /// 报错，绝不悄悄覆盖。
    #[default]
    Fail,
    Overwrite,
    KeepBoth,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub direction: Direction,
    /// 上传时是本机路径，下载时是远端路径。
    pub source: String,
    pub target_dir: String,
    #[serde(default)]
    pub on_conflict: OnConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Queued,
    Running,
    Done,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    pub id: u64,
    pub direction: Direction,
    pub name: String,
    pub state: State,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    pub error: Option<String>,
    /// 完成后文件所在的完整路径。
    pub result: Option<String>,
}

type Claims = Arc<Mutex<HashSet<(Direction, String)>>>;
// One local filesystem across all desktop and terminal windows; remote upload
// reservations remain private to the corresponding queue.
static DOWNLOADS: LazyLock<Claims> = LazyLock::new(Claims::default);

pub struct Transfers {
    next_id: AtomicU64,
    slots: Semaphore,
    active: Mutex<HashMap<u64, CancellationToken>>,
    /// 正在写入的目标。防止两个同名文件同时写到一处。
    claimed: Claims,
}

impl Default for Transfers {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            slots: Semaphore::new(CONCURRENT_TASKS),
            active: Mutex::default(),
            claimed: Arc::default(),
        }
    }
}

impl Transfers {
    /// 加入队列并立即返回编号，进度通过 `report` 通知。
    pub fn start(
        self: &Arc<Self>,
        files: Arc<RemoteFiles>,
        job: Job,
        report: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<u64> {
        let task = Task {
            id: self.next_id.fetch_add(1, Relaxed),
            direction: job.direction,
            overwrite: job.on_conflict == OnConflict::Overwrite,
            name: source_name(job.direction, &job.source)?,
            cancel: CancellationToken::new(),
            claimed: match job.direction {
                Direction::Upload => self.claimed.clone(),
                Direction::Download => DOWNLOADS.clone(),
            },
            done_bytes: AtomicU64::new(0),
            total_bytes: AtomicU64::new(0),
            done_files: AtomicU64::new(0),
            total_files: AtomicU64::new(0),
            report: Box::new(report),
        };
        let id = task.id;
        self.active.lock().unwrap().insert(id, task.cancel.clone());
        let transfers = self.clone();
        tokio::spawn(async move {
            task.send(State::Queued, None, None);
            let result = transfers.run(&task, &files, &job).await;
            transfers.active.lock().unwrap().remove(&id);
            match result {
                Ok(path) => task.send(State::Done, None, Some(path)),
                Err(error) if error.kind == ErrorKind::Canceled => {
                    task.send(State::Canceled, None, None)
                }
                Err(error) => task.send(State::Failed, Some(error.message), None),
            }
        });
        Ok(id)
    }

    pub fn cancel(&self, id: u64) {
        if let Some(cancel) = self.active.lock().unwrap().get(&id) {
            cancel.cancel();
        }
    }

    pub fn cancel_all(&self) {
        for cancel in self.active.lock().unwrap().values() {
            cancel.cancel();
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap().len()
    }

    async fn run(&self, task: &Task, files: &RemoteFiles, job: &Job) -> Result<String> {
        let _slot = tokio::select! {
            () = task.cancel.cancelled() => return Err(AppError::canceled()),
            slot = self.slots.acquire() => slot.map_err(|error| AppError::other(error.to_string()))?,
        };
        let work = async {
            let connection = tokio::select! {
                () = task.cancel.cancelled() => return Err(AppError::canceled()),
                connection = files.connection() => connection?,
            };
            match job.direction {
                Direction::Upload => task.upload(&connection, job).await,
                Direction::Download => task.download(&connection, job).await,
            }
        };
        tokio::pin!(work);
        let mut tick = interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = tick.tick() => task.send(State::Running, None, None),
            }
        }
    }
}

/// 目标位置已有同名内容的来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conflict {
    pub source: String,
    pub name: String,
}

pub async fn conflicts(
    files: &RemoteFiles,
    direction: Direction,
    sources: &[String],
    target_dir: &str,
) -> Result<Vec<Conflict>> {
    let mut wanted = Vec::new();
    for source in sources {
        wanted.push(Conflict {
            source: source.clone(),
            name: source_name(direction, source)?,
        });
    }
    match direction {
        Direction::Upload => {
            let connection = files.connection().await?;
            let dir = connection.expand(target_dir);
            let mut existing = Vec::new();
            for item in wanted {
                if connection.exists(&join(&dir, &item.name)).await? {
                    existing.push(item);
                }
            }
            Ok(existing)
        }
        Direction::Download => {
            let dir = Path::new(target_dir);
            wanted.retain(|item| dir.join(&item.name).symlink_metadata().is_ok());
            Ok(wanted)
        }
    }
}

struct Task {
    overwrite: bool,
    id: u64,
    direction: Direction,
    name: String,
    cancel: CancellationToken,
    claimed: Claims,
    done_bytes: AtomicU64,
    total_bytes: AtomicU64,
    done_files: AtomicU64,
    total_files: AtomicU64,
    report: Box<dyn Fn(Progress) + Send + Sync>,
}

struct LocalFile {
    path: PathBuf,
    relative: String,
    size: u64,
    executable: bool,
}

struct RemoteFile {
    path: String,
    relative: PathBuf,
    size: u64,
}

/// 要传的全部内容。单个文件的 `relative` 是空的。
struct Tree<File, Dir> {
    is_dir: bool,
    /// 上级目录总在下级前面。
    dirs: Vec<Dir>,
    files: Vec<File>,
    /// 读不了的内容，最后一并告诉用户。
    unreadable: Vec<AppError>,
}

impl Task {
    fn send(&self, state: State, error: Option<String>, result: Option<String>) {
        (self.report)(Progress {
            tab_id: None,
            id: self.id,
            direction: self.direction,
            name: self.name.clone(),
            state,
            done_bytes: self.done_bytes.load(Relaxed),
            total_bytes: self.total_bytes.load(Relaxed),
            done_files: self.done_files.load(Relaxed),
            total_files: self.total_files.load(Relaxed),
            error,
            result,
        });
    }

    fn set_totals(&self, sizes: impl Iterator<Item = u64>) {
        let (count, bytes) = sizes.fold((0, 0), |(count, bytes), size| (count + 1, bytes + size));
        self.total_files.store(count, Relaxed);
        self.total_bytes.store(bytes, Relaxed);
    }

    async fn upload(&self, connection: &Connection, job: &Job) -> Result<String> {
        let source = PathBuf::from(&job.source);
        let tree = tokio::task::spawn_blocking(move || scan_local(&source))
            .await
            .map_err(|error| AppError::other(error.to_string()))??;
        self.set_totals(tree.files.iter().map(|file| file.size));

        let dir = connection.expand(&job.target_dir);
        let (root, _claim) = self
            .choose_target(job.on_conflict, tree.is_dir, |name| {
                let path = join(&dir, name);
                async move {
                    let existing = connection.is_dir(&path).await?;
                    Ok((path, existing))
                }
            })
            .await?;
        if tree.is_dir {
            connection.ensure_dir(&root).await?;
        }
        for dir in &tree.dirs {
            if self.cancel.is_cancelled() {
                return Err(AppError::canceled());
            }
            connection.ensure_dir(&join(&root, dir)).await?;
        }

        let stop = self.cancel.child_token();
        let files = tree
            .files
            .iter()
            .map(|file| self.upload_file(connection, file, join(&root, &file.relative), &stop));
        self.run_all(files, tree.unreadable, &stop).await?;
        Ok(root)
    }

    async fn upload_file(
        &self,
        connection: &Connection,
        file: &LocalFile,
        target: String,
        stop: &CancellationToken,
    ) -> Result<()> {
        if stop.is_cancelled() {
            return Err(AppError::canceled());
        }
        let source = tokio::fs::File::open(&file.path).await.map_err(|error| {
            AppError::local(&format!("读取 {} 失败", self.label(&file.relative)), &error)
        })?;
        let (dir, _) = target.rsplit_once('/').unwrap_or(("", &target));
        let part = join(if dir.is_empty() { "/" } else { dir }, &part_name()?);
        let what = format!("上传 {} 失败", self.label(&file.relative));
        let mut attributes = FileAttributes::empty();
        attributes.permissions = Some(if file.executable { 0o700 } else { 0o600 });
        let writer = connection
            .sftp
            .open_with_flags_and_attributes(
                &part,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                attributes,
            )
            .await
            .map_err(|error| remote_error(&what, &error))?;

        let copied = self.copy(source, writer, stop, file.size).await;
        let result = match copied {
            Ok(()) => {
                connection
                    .publish(&part, &target, &what, self.overwrite)
                    .await
            }
            Err(CopyError::Read(error)) => Err(AppError::local(&what, &error)),
            Err(CopyError::Write(error)) => Err(remote_io_error(&what, &error)),
            Err(CopyError::Stopped(error)) => Err(error),
        };
        if result.is_err() && !connection.is_closed() {
            let _ = timeout(Duration::from_secs(5), connection.sftp.remove_file(&part)).await;
        }
        // 连接断开后，正在进行的操作报的错五花八门，统一成“连接中断”。
        result.map_err(|error| match connection.is_closed() {
            true if error.kind != ErrorKind::Canceled => {
                AppError::network(format!("{what}：连接中断"))
            }
            _ => error,
        })
    }

    async fn download(&self, connection: &Connection, job: &Job) -> Result<String> {
        let tree = scan_remote(connection, &job.source, &self.cancel).await?;
        self.set_totals(tree.files.iter().map(|file| file.size));

        let dir = PathBuf::from(&job.target_dir);
        let (root, _claim) = self
            .choose_target(job.on_conflict, tree.is_dir, |name| {
                let path = dir.join(name);
                async move {
                    let existing = path.symlink_metadata().ok().map(|_| path.is_dir());
                    Ok((path.to_string_lossy().into_owned(), existing))
                }
            })
            .await?;
        let root = PathBuf::from(root);
        let create = |path: PathBuf| match fs::create_dir(&path) {
            Ok(()) => Ok(()),
            Err(e)
                if self.overwrite
                    && e.kind() == io::ErrorKind::AlreadyExists
                    && path
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_dir() && !is_link(&m)) =>
            {
                Ok(())
            }
            Err(e) => Err(AppError::local("创建本机文件夹失败", &e)),
        };
        if tree.is_dir {
            create(root.clone())?;
        }
        for dir in &tree.dirs {
            create(root.join(dir))?;
        }

        let stop = self.cancel.child_token();
        let files = tree.files.iter().map(|file| {
            let target = match file.relative.as_os_str().is_empty() {
                true => root.clone(),
                false => root.join(&file.relative),
            };
            self.download_file(connection, file, target, &stop)
        });
        self.run_all(files, tree.unreadable, &stop).await?;
        Ok(root.to_string_lossy().into_owned())
    }

    async fn download_file(
        &self,
        connection: &Connection,
        file: &RemoteFile,
        target: PathBuf,
        stop: &CancellationToken,
    ) -> Result<()> {
        if stop.is_cancelled() {
            return Err(AppError::canceled());
        }
        let label = self.label(&file.relative.to_string_lossy());
        let what = format!("下载 {label} 失败");
        let source = connection
            .sftp
            .open(&file.path)
            .await
            .map_err(|error| remote_error(&what, &error))?;
        let part = target.with_file_name(part_name()?);
        let save = format!("保存 {label} 失败");
        let mut options = tokio::fs::OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        let writer = options
            .write(true)
            .create_new(true)
            .open(&part)
            .await
            .map_err(|error| AppError::local(&save, &error))?;

        let result = match self.copy(source, writer, stop, file.size).await {
            Ok(()) => publish_local(&part, &target, self.overwrite)
                .map_err(|error| AppError::local(&save, &error)),
            Err(CopyError::Read(error)) => Err(remote_io_error(&what, &error)),
            Err(CopyError::Write(error)) => Err(AppError::local(&save, &error)),
            Err(CopyError::Stopped(error)) => Err(error),
        };
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result.map_err(|error| match connection.is_closed() {
            true if error.kind != ErrorKind::Canceled => {
                AppError::network(format!("{what}：连接中断"))
            }
            _ => error,
        })
    }

    async fn copy(
        &self,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
        stop: &CancellationToken,
        expected: u64,
    ) -> std::result::Result<(), CopyError> {
        let mut copied = 0u64;
        let mut buffer = vec![0; 256 * 1024];
        let stalled = || CopyError::Stopped(AppError::network("网络长时间没有响应，传输已停止"));
        loop {
            let step = async {
                let read = from.read(&mut buffer).await.map_err(CopyError::Read)?;
                match read {
                    // 写入的确认是异步的，关闭时才能拿到最后的结果。
                    0 => to.shutdown().await.map_err(CopyError::Write)?,
                    _ => to
                        .write_all(&buffer[..read])
                        .await
                        .map_err(CopyError::Write)?,
                }
                Ok(read)
            };
            let read = tokio::select! {
                biased;
                () = stop.cancelled() => return Err(CopyError::Stopped(AppError::canceled())),
                step = timeout(STALL_LIMIT, step) => step.map_err(|_| stalled())??,
            };
            copied += read as u64;
            if copied > expected || (read == 0 && copied != expected) {
                return Err(CopyError::Stopped(AppError::other(
                    "源文件大小已变化，未替换目标文件，请重试",
                )));
            }
            if read == 0 {
                return Ok(());
            }
            self.done_bytes.fetch_add(read as u64, Relaxed);
        }
    }

    /// 同时传几个文件，直到全部结束。单个文件失败时继续传其他的，连接断开或取消时全部停下。
    async fn run_all<F: Future<Output = Result<()>>>(
        &self,
        mut waiting: impl Iterator<Item = F>,
        mut failures: Vec<AppError>,
        stop: &CancellationToken,
    ) -> Result<()> {
        let mut running: FuturesUnordered<F> = waiting.by_ref().take(CONCURRENT_FILES).collect();
        let mut fatal: Option<AppError> = None;
        // 停下时也要等每个文件清理完临时文件，不能提前返回。
        while let Some(result) = running.next().await {
            running.extend(waiting.next());
            match result {
                Ok(()) => {
                    self.done_files.fetch_add(1, Relaxed);
                }
                Err(error) if matches!(error.kind, ErrorKind::Network | ErrorKind::Canceled) => {
                    stop.cancel();
                    fatal.get_or_insert(error);
                }
                Err(error) => failures.push(error),
            }
        }
        if let Some(error) = fatal {
            return Err(error);
        }
        match failures.len() {
            0 => Ok(()),
            1 => Err(failures.remove(0)),
            count => Err(AppError::other(format!(
                "有 {count} 个文件没传成功。{}",
                failures[0].message
            ))),
        }
    }

    /// 决定最终写到哪里。`look` 返回某个名字的完整路径，以及那里已有的是不是文件夹。
    async fn choose_target<F>(
        &self,
        on_conflict: OnConflict,
        is_dir: bool,
        look: impl Fn(&str) -> F,
    ) -> Result<(String, Claim)>
    where
        F: Future<Output = Result<(String, Option<bool>)>>,
    {
        for number in 1..1000 {
            let name = match number {
                1 => self.name.clone(),
                _ => numbered(&self.name, number, is_dir),
            };
            let (path, existing) = look(&name).await?;
            let claim = Claim::new(&self.claimed, (self.direction, path.clone()));
            match (existing, claim) {
                (None, Some(claim)) => return Ok((path, claim)),
                (Some(was_dir), Some(claim)) if on_conflict == OnConflict::Overwrite => {
                    if was_dir != is_dir {
                        let kind = if was_dir { "文件夹" } else { "文件" };
                        return Err(AppError::other(format!(
                            "目标位置有同名的{kind}“{name}”，不能覆盖"
                        )));
                    }
                    return Ok((path, claim));
                }
                _ if on_conflict == OnConflict::KeepBoth => {}
                (_, None) => return Err(AppError::other(format!("同名文件“{name}”正在传输"))),
                _ => return Err(AppError::other(format!("目标位置已有同名的“{name}”"))),
            }
        }
        Err(AppError::other("同名文件太多，请先整理目标文件夹"))
    }

    fn label(&self, relative: &str) -> String {
        match relative {
            "" => self.name.clone(),
            _ => relative.to_owned(),
        }
    }
}

enum CopyError {
    Read(io::Error),
    Write(io::Error),
    Stopped(AppError),
}

struct Claim {
    all: Claims,
    key: (Direction, String),
}

impl Claim {
    fn new(all: &Claims, mut key: (Direction, String)) -> Option<Self> {
        if key.0 == Direction::Download {
            // Treat case and Unicode aliases conservatively on macOS/Windows.
            let path = Path::new(&key.1);
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                // The enclosing download may not have created its directory yet.
                let dir = parent
                    .ancestors()
                    .find_map(|base| {
                        let canonical = base.canonicalize().ok()?;
                        Some(canonical.join(parent.strip_prefix(base).ok()?))
                    })
                    .unwrap_or_else(|| parent.to_owned());
                key.1 = dir
                    .join(name)
                    .to_string_lossy()
                    .nfc()
                    .collect::<String>()
                    .to_lowercase();
            }
        }
        let mut claims = all.lock().unwrap();
        if key.0 == Direction::Download
            && claims.iter().any(|(_, other)| {
                Path::new(other).starts_with(&key.1) || Path::new(&key.1).starts_with(other)
            })
        {
            return None;
        }
        claims.insert(key.clone()).then(|| Self {
            all: all.clone(),
            key,
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.all.lock().unwrap().remove(&self.key);
    }
}

/// 传到目标位置后的名字。
fn source_name(direction: Direction, source: &str) -> Result<String> {
    let name = match direction {
        // Mac 上的重音字母、日韩文字可能是拆开存的，在 Linux 上会显示成乱码或搜不到。
        Direction::Upload => Path::new(source)
            .file_name()
            .map(|name| name.to_string_lossy().nfc().collect::<String>()),
        Direction::Download => source
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .map(str::to_owned),
    };
    let name = name
        .filter(|name| is_safe_name(name))
        .ok_or_else(|| AppError::other(format!("不能传输“{source}”")))?;
    if direction == Direction::Download {
        check_download_name(&name)?;
    }
    Ok(name)
}

// 对远端文件名的检查必须早于 Path::join，包括子目录和冲突检查。
fn check_download_name(name: &str) -> Result<()> {
    if cfg!(windows) && !valid_windows_name(name) {
        return Err(AppError::other(format!(
            "Windows 不支持文件名“{name}”，请在远端改名后再下载"
        )));
    }
    Ok(())
}

fn valid_windows_name(name: &str) -> bool {
    if !is_safe_name(name)
        || name.ends_with(['.', ' '])
        || name.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(|c| c < ' ')
    {
        return false;
    }
    // Windows 对带扩展名的设备名和上标数字也有保留规则。
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Windows 的 junction 也能重定向目录，不仅仅是符号链接。
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(unix)]
    meta.is_symlink()
}

/// 临时文件名与目标名无关，且创建时必须独占。
fn part_name() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| AppError::other("无法生成临时文件名"))?;
    Ok(format!(".{:032x}{PART_SUFFIX}", u128::from_ne_bytes(bytes)))
}

fn publish_local(part: &Path, target: &Path, overwrite: bool) -> io::Result<()> {
    if overwrite {
        return fs::rename(part, target);
    }
    // 原子地占用新文件名。用户确认后又出现的文件也不能覆盖。
    fs::hard_link(part, target)?;
    fs::remove_file(part)
}

/// `报告.pdf` → `报告 (2).pdf`
fn numbered(name: &str, number: usize, is_dir: bool) -> String {
    let split = match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => match name[..dot].strip_suffix(".tar") {
            Some(stem) if !stem.is_empty() => stem.len(),
            _ => dot,
        },
        _ => name.len(),
    };
    let (stem, extension) = name.split_at(split);
    format!("{stem} ({number}){extension}")
}

fn scan_local(source: &Path) -> Result<Tree<LocalFile, String>> {
    let failed =
        |error: io::Error| AppError::local(&format!("读取 {} 失败", source.display()), &error);
    let meta = fs::symlink_metadata(source).map_err(failed)?;
    let mut tree = Tree {
        is_dir: meta.is_dir(),
        dirs: Vec::new(),
        files: Vec::new(),
        unreadable: Vec::new(),
    };
    if is_link(&meta) {
        return Err(AppError::other(format!(
            "{} 是链接，已跳过",
            source.display()
        )));
    }
    if meta.is_dir() {
        // 顶层文件夹打不开时直接报错，例如没有获得系统授权。
        fs::read_dir(source).map_err(failed)?;
        scan_local_dir(source, "", &mut tree);
    } else {
        add_local_file(source.to_owned(), String::new(), &meta, &mut tree);
    }
    Ok(tree)
}

fn scan_local_dir(dir: &Path, relative: &str, tree: &mut Tree<LocalFile, String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            let what = format!("读取 {} 失败", dir.display());
            return tree.unreadable.push(AppError::local(&what, &error));
        }
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name: String = entry.file_name().to_string_lossy().nfc().collect();
        if name == ".DS_Store" {
            continue;
        }
        let path = entry.path();
        let relative = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        // 不上传链接指向的其他文件。
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                let what = format!("读取 {relative} 失败");
                tree.unreadable.push(AppError::local(&what, &error));
                continue;
            }
        };
        if is_link(&meta) {
            tree.unreadable
                .push(AppError::other(format!("{relative} 是链接，已跳过")));
            continue;
        }
        if !meta.is_dir() {
            add_local_file(path, relative, &meta, tree);
            continue;
        }
        tree.dirs.push(relative.clone());
        scan_local_dir(&path, &relative, tree);
    }
}

fn add_local_file(
    path: PathBuf,
    relative: String,
    meta: &fs::Metadata,
    tree: &mut Tree<LocalFile, String>,
) {
    // 打开管道之类的特殊文件会一直卡住。
    if !meta.is_file() {
        let message = format!("{} 不是普通文件，已跳过", path.display());
        return tree.unreadable.push(AppError::other(message));
    }
    tree.files.push(LocalFile {
        path,
        relative,
        size: meta.len(),
        #[cfg(unix)]
        executable: std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0,
        #[cfg(windows)]
        executable: false,
    });
}

async fn scan_remote(
    connection: &Connection,
    source: &str,
    cancel: &CancellationToken,
) -> Result<Tree<RemoteFile, PathBuf>> {
    let what = format!("读取 {source} 失败");
    let meta = connection
        .sftp
        .symlink_metadata(source)
        .await
        .map_err(|error| remote_error(&what, &error))?;
    let mut tree = Tree {
        is_dir: meta.is_dir(),
        dirs: Vec::new(),
        files: Vec::new(),
        unreadable: Vec::new(),
    };
    if !meta.is_dir() {
        add_remote_file(source.to_owned(), PathBuf::new(), &meta, &mut tree);
        return Ok(tree);
    }

    // macOS 和 Windows 默认不区分大小写，远端的 A.txt 和 a.txt 存到本机会互相覆盖，需要改名。
    let mut used = HashSet::new();
    let mut pending = vec![(source.to_owned(), PathBuf::new())];
    while let Some((dir, relative)) = pending.pop() {
        if cancel.is_cancelled() {
            return Err(AppError::canceled());
        }
        let entries = match connection.sftp.read_dir(&dir).await {
            Ok(entries) => entries,
            Err(error) => {
                let error = remote_error(&format!("读取 {dir} 失败"), &error);
                if error.kind == ErrorKind::Network || relative.as_os_str().is_empty() {
                    return Err(error);
                }
                tree.unreadable.push(error);
                continue;
            }
        };
        for entry in entries {
            let name = entry.file_name();
            if !is_safe_name(&name) {
                continue;
            }
            if let Err(error) = check_download_name(&name) {
                tree.unreadable.push(error);
                continue;
            }
            let path = join(&dir, &name);
            let meta = entry.metadata();
            let local = (1..)
                .map(|number| match number {
                    1 => relative.join(&name),
                    _ => relative.join(numbered(&name, number, meta.is_dir())),
                })
                .find(|local| {
                    used.insert(
                        local
                            .to_string_lossy()
                            .nfc()
                            .collect::<String>()
                            .to_lowercase(),
                    )
                })
                .unwrap_or_default();
            if !meta.is_dir() {
                add_remote_file(path, local, &meta, &mut tree);
                continue;
            }
            tree.dirs.push(local.clone());
            pending.push((path, local));
        }
    }
    Ok(tree)
}

fn add_remote_file(
    path: String,
    relative: PathBuf,
    meta: &FileAttributes,
    tree: &mut Tree<RemoteFile, PathBuf>,
) {
    if !meta.is_regular() {
        let message = format!("{path} 不是普通文件，已跳过");
        return tree.unreadable.push(AppError::other(message));
    }
    tree.files.push(RemoteFile {
        path,
        relative,
        size: meta.size.unwrap_or(0),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_names_before_the_extension() {
        assert_eq!(numbered("报告.pdf", 2, false), "报告 (2).pdf");
        assert_eq!(numbered("a.tar.gz", 3, false), "a (3).tar.gz");
        assert_eq!(numbered(".bashrc", 2, false), ".bashrc (2)");
        assert_eq!(numbered(".tar.gz", 2, false), ".tar (2).gz");
        assert_eq!(numbered("README", 2, false), "README (2)");
        assert_eq!(numbered("v1.2", 2, true), "v1.2 (2)");
    }

    #[test]
    fn publishing_without_overwrite_preserves_new_files() {
        let dir = std::env::temp_dir().join(part_name().unwrap());
        fs::create_dir(&dir).unwrap();
        let old = dir.join("已存在");
        let temp = dir.join(part_name().unwrap());
        fs::write(&old, b"old").unwrap();
        fs::write(&temp, b"new").unwrap();
        assert!(publish_local(&temp, &old, false).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"old");
        publish_local(&temp, &old, true).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"new");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn downloads_reserve_across_queues_and_release_on_drop() {
        let root = std::env::temp_dir();
        let claim = |name: &str| {
            Claim::new(
                &DOWNLOADS,
                (
                    Direction::Download,
                    root.join(name).to_string_lossy().into(),
                ),
            )
        };
        let first = claim("T5-Café").unwrap();
        assert!(claim("t5-cafe\u{301}").is_none());
        assert!(claim("T5-Café/child").is_none());
        assert!(claim("T5-Café (2)").is_some());
        drop(first);
        assert!(claim("T5-Café").is_some());
    }

    #[test]
    fn upload_names_are_composed() {
        let decomposed = "/tmp/cafe\u{301}.txt";
        assert_eq!(
            source_name(Direction::Upload, decomposed).unwrap(),
            "caf\u{e9}.txt"
        );
        assert_eq!(
            source_name(Direction::Upload, "/tmp/资料/").unwrap(),
            "资料"
        );
        assert_eq!(
            source_name(Direction::Download, "/home/u/a b").unwrap(),
            "a b"
        );
        assert!(source_name(Direction::Upload, "/").is_err());
        assert!(source_name(Direction::Download, "/home/..").is_err());
    }

    #[test]
    fn windows_download_names_are_single_files_not_paths_or_devices() {
        for name in [
            r"..\other",
            r"C:\data",
            r"\\host\file",
            r"sub\file",
            "a/b",
            "a:stream",
            "NUL",
            "nul.txt",
            "aux .log",
            "Com1.csv",
            "LPT²",
            "conout$",
            "PRN",
            "a*",
            "a?",
            "a\n",
            "a.",
            "a ",
            ".",
            "..",
            "",
        ] {
            assert!(!valid_windows_name(name), "{name:?}");
        }
        for name in [
            "报告 2026.pdf",
            "com10.zip",
            "a.b.c",
            ".bashrc",
            "CONSOLE.txt",
        ] {
            assert!(valid_windows_name(name), "{name:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_local_only() {
        assert_eq!(
            source_name(Direction::Upload, r"D:\资料\报告.txt").unwrap(),
            "报告.txt"
        );
        assert!(source_name(Direction::Download, r"/home/u/..\file").is_err());
        assert!(source_name(Direction::Download, "/home/u/nul").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn scanning_skips_links() {
        let root = std::env::temp_dir().join(format!("vnc-client-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/file.txt"), b"hello").unwrap();
        fs::write(root.join(".DS_Store"), b"x").unwrap();
        std::os::unix::fs::symlink("..", root.join("a/up")).unwrap();
        std::os::unix::fs::symlink("a/b/file.txt", root.join("link.txt")).unwrap();
        let tree = scan_local(&root).unwrap();
        let mut files: Vec<_> = tree
            .files
            .iter()
            .map(|file| file.relative.as_str())
            .collect();
        files.sort();
        assert_eq!(files, ["a/b/file.txt"]);
        assert_eq!(tree.dirs, ["a", "a/b"]);
        assert_eq!(tree.unreadable.len(), 2);
        fs::remove_dir_all(&root).unwrap();
    }
}
