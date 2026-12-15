//! Opt-in local undo history. A transaction is visible only after its write phase succeeds.
use crate::{file_lock, snapshot};
use anyhow::{bail, ensure, Context, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, Metadata};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const KEEP: usize = 32;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const SUFFIX: &str = ".json.gz";

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub struct Fingerprint {
    identity: (u64, u64),
    mode: u32,
    sha256: String,
}

impl Fingerprint {
    pub fn new(file: &File, meta: &Metadata, bytes: &[u8]) -> std::io::Result<Self> {
        Ok(Self {
            identity: file_lock::info(file, meta)?.0,
            mode: mode(meta),
            sha256: snapshot::full_tag(bytes),
        })
    }
}

#[cfg(unix)]
pub fn mode(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
pub fn mode(meta: &Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

/// Permissions to put on a file from a journaled `mode`. `base` must be that file's own current
/// permissions: Windows has only a read-only flag, and attributes copied from a directory make
/// `SetFileInformationByHandle` fail with ERROR_INVALID_PARAMETER.
pub fn permissions(base: &fs::Permissions, mode: u32) -> fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = base;
        fs::Permissions::from_mode(mode & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let mut value = base.clone();
        value.set_readonly(mode != 0);
        value
    }
}

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub path: PathBuf,
    pub before: Option<String>,
    pub mode: Option<u32>,
    pub after: Option<Fingerprint>,
}

#[derive(Deserialize, Serialize)]
pub struct Record {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub created_dirs: Vec<PathBuf>,
}

/// `<state>/batchx`: the parent of the undo journal, the retry store and the call log.
pub fn state_root() -> Result<PathBuf> {
    Ok(base()?
        .parent()
        .context("state directory has no parent")?
        .to_path_buf())
}

fn base() -> Result<PathBuf> {
    let home = || {
        std::env::var_os(if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        })
        .map(PathBuf::from)
    };
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home().map(|p| {
                if cfg!(windows) {
                    p
                } else {
                    p.join(".local/state")
                }
            })
        })
        .filter(|p| p.is_absolute())
        .context("no absolute state directory available")?;
    Ok(base.join("batchx").join("undo-private"))
}

fn private_dir() -> Result<PathBuf> {
    let dir = base()?;
    let parent = dir.parent().expect("journal parent");
    fs::create_dir_all(parent)?;
    let create = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&dir)
        }
        #[cfg(not(unix))]
        {
            fs::create_dir(&dir)
        }
    };
    match create {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(meta.is_dir(), "undo directory is not a real directory");
    #[cfg(unix)]
    ensure!(
        mode(&meta) & 0o077 == 0,
        "undo directory must be private (0700)"
    );
    Ok(dir)
}

pub struct Pending {
    temp: tempfile::NamedTempFile,
    dir: PathBuf,
    id: String,
}

impl Pending {
    pub fn new(total_bytes: usize, paths: impl Iterator<Item = PathBuf>) -> Result<Self> {
        // A JSON string can expand up to 6x due to escapes. Reject oversized history before writing.
        let paths_bytes = paths
            .map(|p| p.as_os_str().len().saturating_add(512))
            .sum::<usize>();
        ensure!(
            (total_bytes.saturating_add(paths_bytes).saturating_mul(6) as u64) < MAX_BYTES,
            "undo entry would exceed the journal size limit; retry without journal"
        );
        let dir = private_dir()?;
        let temp = tempfile::Builder::new()
            .prefix("pending-")
            .rand_bytes(24)
            .tempfile_in(&dir)?;
        let id = temp
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("pending-"))
            .context("could not identify journal entry")?
            .to_owned();
        Ok(Self { temp, dir, id })
    }

    pub fn save(mut self, record: &Record, durable: bool) -> Result<String> {
        let mut gz = GzEncoder::new(self.temp.as_file_mut(), Compression::fast());
        serde_json::to_writer(&mut gz, record)?;
        gz.finish()?.flush()?;
        if durable {
            self.temp.as_file().sync_all()?;
        }
        self.temp
            .persist_noclobber(self.dir.join(format!("{}{SUFFIX}", self.id)))?;
        if let Err(e) = prune(&self.dir) {
            eprintln!("batchx: could not prune journal: {e:#}");
        }
        Ok(self.id)
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn prune(dir: &Path) -> Result<()> {
    let mut files: Vec<_> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|ent| {
            let name = ent.file_name();
            let id = name.to_str()?.strip_suffix(SUFFIX)?;
            let meta = fs::symlink_metadata(ent.path()).ok()?;
            (valid_id(id) && meta.is_file()).then(|| (meta.modified().ok(), ent.path()))
        })
        .collect();
    files.sort_unstable();
    let extra = files.len().saturating_sub(KEEP);
    for (_, path) in files.into_iter().take(extra) {
        let Ok(f) = file_lock::open(&path) else {
            continue;
        };
        if file_lock::exclusive(&f).is_ok() {
            file_lock::remove(&path)?;
        }
    }
    Ok(())
}

const LIST_FILES_SHOWN: usize = 10;

/// What `--list` and the MCP `tx_list` tool show: enough to pick a transaction, not its contents.
#[derive(Serialize)]
pub struct Summary {
    pub tx_id: String,
    pub age_secs: u64,
    pub root: PathBuf,
    pub file_count: usize,
    pub files: Vec<String>,
}

/// Newest journaled transactions whose root lies inside one of `scope` (any root when `None`).
/// An entry another process is using, or one that cannot be read, is skipped.
pub fn recent(scope: Option<&[PathBuf]>, limit: usize) -> Result<Vec<Summary>> {
    let dir = base()?;
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files: Vec<_> = fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter_map(|ent| {
            let name = ent.file_name();
            let id = name.to_str()?.strip_suffix(SUFFIX)?.to_owned();
            let meta = fs::symlink_metadata(ent.path()).ok()?;
            (valid_id(&id) && meta.is_file()).then(|| (meta.modified().ok(), id))
        })
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    let now = std::time::SystemTime::now();
    let mut found = Vec::new();
    for (modified, id) in files {
        if found.len() >= limit {
            break;
        }
        let Ok(loaded) = Loaded::open(&id) else {
            continue;
        };
        let record = &loaded.record;
        if scope.is_some_and(|roots| !roots.iter().any(|r| record.root.starts_with(r))) {
            continue;
        }
        found.push(Summary {
            tx_id: id,
            age_secs: modified
                .and_then(|m| now.duration_since(m).ok())
                .map_or(0, |d| d.as_secs()),
            root: record.root.clone(),
            file_count: record.entries.len(),
            files: record
                .entries
                .iter()
                .take(LIST_FILES_SHOWN)
                .map(|e| e.path.display().to_string())
                .collect(),
        });
    }
    Ok(found)
}

pub struct Loaded {
    pub record: Record,
    _lock: File,
    path: PathBuf,
}

impl Loaded {
    pub fn open(id: &str) -> Result<Self> {
        ensure!(valid_id(id), "invalid transaction id");
        let path = private_dir()?.join(format!("{id}{SUFFIX}"));
        let f = file_lock::open(&path).context("transaction not found")?;
        let meta = f.metadata()?;
        if !meta.is_file() || file_lock::info(&f, &meta)?.1 {
            bail!("invalid journal file");
        }
        file_lock::exclusive(&f).context("transaction is already in use")?;
        let mut contents = Vec::new();
        GzDecoder::new(&f)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut contents)?;
        ensure!(
            contents.len() as u64 <= MAX_BYTES,
            "journal entry exceeds size limit"
        );
        let record = serde_json::from_slice(&contents).context("invalid transaction journal")?;
        Ok(Self {
            record,
            _lock: f,
            path,
        })
    }

    pub fn remove(self) -> Result<()> {
        file_lock::remove(&self.path)
            .context("undo landed but the journal entry could not be removed")
    }
}
