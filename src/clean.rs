//! Strict allowlist for disposable build *files*. The worker never removes a directory.
mod recycle;
pub use recycle::recycle;

use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::*;

const MAX_ITEMS: usize = 500;
const MAX_ENTRIES: usize = 50_000;
const MAX_DEPTH: usize = 16;
const BLOCKED: u32 = FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_SYSTEM;

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub path: PathBuf,
    pub bytes: u64,
    pub kind: &'static str,
    root: PathBuf,
    identity: Identity,
}

#[derive(Default)]
pub struct Scan {
    pub items: Vec<Candidate>,
    pub skipped: usize,
    pub cancelled: bool,
    pub truncated: bool,
}

#[derive(Default)]
pub struct Report {
    pub moved: usize,
    pub skipped: usize,
    pub cancelled: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Identity {
    volume: u32,
    index: u64,
    created: i64,
    written: i64,
    changed: i64,
}

// Compare the opened object, not only the caller-supplied spelling. Reject aliases,
// short names, UNC, and paths with unsupported NT namespace semantics.
fn same_path(file: &File, path: &Path) -> bool {
    let mut buf = [0u16; 272];
    // SAFETY: the borrowed handle is live and buf contains the advertised number of WCHARs.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if n == 0 || n >= buf.len() {
        return false;
    }
    let Ok(name) = String::from_utf16(&buf[..n]) else {
        return false;
    };
    name.strip_prefix(r"\\?\").is_some_and(|actual| {
        path.to_str()
            .is_some_and(|wanted| actual.eq_ignore_ascii_case(wanted))
    })
}

fn open_regular(path: &Path, share: u32) -> Option<File> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_attributes() & BLOCKED != 0 {
        return None;
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(share)
        .open(path)
        .ok()?;
    let attrs = f.metadata().ok()?.file_attributes();
    (attrs & (BLOCKED | FILE_ATTRIBUTE_DIRECTORY) == 0 && same_path(&f, path)).then_some(f)
}

fn identity(f: &File) -> Option<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut times = FILE_BASIC_INFO::default();
    // SAFETY: both structures correspond to the queried APIs and the handle stays open.
    unsafe {
        if GetFileInformationByHandle(f.as_raw_handle(), &mut info) == 0
            || GetFileInformationByHandleEx(
                f.as_raw_handle(),
                FileBasicInfo,
                (&raw mut times).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return None;
        }
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if index == 0
        || info.nNumberOfLinks != 1
        || info.dwFileAttributes & FILE_ATTRIBUTE_READONLY != 0
    {
        return None;
    }
    Some(Identity {
        volume: info.dwVolumeSerialNumber,
        index,
        created: times.CreationTime,
        written: times.LastWriteTime,
        changed: times.ChangeTime,
    })
}

fn excluded(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    name.starts_with(['.', '$'])
        || name.ends_with([' ', '.'])
        || name.contains(':')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "node_modules"
                | "vendor"
                | "site-packages"
                | "venv"
                | "env"
                | "conda-meta"
                | "dist"
                | "out"
                | "build"
                | "target"
                | "release"
                | "bin"
                | "obj"
        )
}

// Denying FILE_SHARE_DELETE pins each ancestor during traversal or a shell operation.
fn lock_dir(path: &Path) -> Option<File> {
    if excluded(path) || fs::symlink_metadata(path).ok()?.file_attributes() & BLOCKED != 0 {
        return None;
    }
    let dir = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
        .ok()?;
    let meta = dir.metadata().ok()?;
    if !meta.is_dir()
        || meta.file_attributes() & BLOCKED != 0
        || !same_path(&dir, path)
        || path.join("pyvenv.cfg").symlink_metadata().is_ok()
        || path.join("conda-meta").symlink_metadata().is_ok()
    {
        return None;
    }
    Some(dir)
}

fn lock_chain(path: &Path) -> Option<Vec<File>> {
    let mut components = path.components();
    let Component::Prefix(prefix) = components.next()? else {
        return None;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    if components.next()? != Component::RootDir
        || path.parent().is_none()
        || path.as_os_str().encode_wide().count() >= 260
    {
        return None;
    }
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: drive is a NUL-terminated local volume root. DRIVE_FIXED = 3.
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
        return None;
    }
    let mut dir = PathBuf::from(format!("{}:\\", letter as char));
    let mut locks = Vec::new();
    for part in components {
        let Component::Normal(name) = part else {
            return None;
        };
        dir.push(name);
        locks.push(lock_dir(&dir)?);
    }
    Some(locks)
}

fn is_project(root: &Path) -> bool {
    // Compare normalized components so a trailing slash cannot turn a home
    // directory (which may contain an unrelated package.json) into a project.
    let normalized = root.components().collect::<PathBuf>();
    let broad = ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP", "PUBLIC"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|s| Path::new(&s).components().collect::<PathBuf>())
        .any(|p| p.as_os_str().eq_ignore_ascii_case(normalized.as_os_str()));
    if broad
        || root.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            matches!(
                n.to_ascii_lowercase().as_str(),
                "users" | "desktop" | "documents" | "downloads" | "appdata"
            )
        })
    {
        return false;
    }
    if [
        "pyproject.toml",
        "setup.py",
        "requirements.txt",
        "package.json",
        "tsconfig.json",
        "Cargo.toml",
    ]
    .iter()
    .any(|f| root.join(f).symlink_metadata().is_ok_and(|m| m.is_file()))
    {
        return true;
    }
    let Ok(entries) = root.read_dir() else {
        return false;
    };
    entries.take(512).flatten().any(|e| {
        e.file_type().is_ok_and(|t| t.is_file())
            && e.file_name().to_str().is_some_and(|n| {
                n.ends_with(".py") || (n.starts_with("tsconfig.") && n.ends_with(".json"))
            })
    })
}

fn source_for(path: &Path) -> Option<(&'static str, PathBuf)> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_str()?;
    if let Some(stem) = name.strip_suffix(".tsbuildinfo")
        && (stem == "tsconfig" || stem.starts_with("tsconfig."))
    {
        return Some(("TypeScript", dir.join(format!("{stem}.json"))));
    }
    if dir.file_name()? != "__pycache__" {
        return None;
    }
    let key = name.strip_suffix(".pyc")?;
    let key = key
        .strip_suffix(".opt-1")
        .or_else(|| key.strip_suffix(".opt-2"))
        .unwrap_or(key);
    let (stem, tag) = key.rsplit_once(".cpython-")?;
    let tag = tag.strip_suffix('t').unwrap_or(tag);
    if stem.is_empty()
        || !matches!(tag.len(), 2 | 3)
        || !tag.starts_with('3')
        || !tag.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(("Python", dir.parent()?.join(format!("{stem}.py"))))
}

fn recognized(file: &mut File, kind: &str, bytes: u64) -> bool {
    if kind == "Python" {
        // A tagged CPython cache has a 16-byte header and a marshalled code object.
        let mut h = [0; 17];
        return bytes <= 64 * 1024 * 1024
            && file.read_exact(&mut h).is_ok()
            && &h[2..4] == b"\r\n"
            && h[4] <= 3
            && h[5..8] == [0; 3]
            && h[16] & 0x7f == b'c';
    }
    if bytes > 4 * 1024 * 1024 {
        return false;
    }
    let mut raw = Vec::with_capacity(bytes as usize);
    if file.take(bytes).read_to_end(&mut raw).is_err() {
        return false;
    }
    // Check the container shape without allocating a tree of nested JSON objects.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct BuildInfo<'a> {
        version: &'a str,
        root: Option<Vec<serde::de::IgnoredAny>>,
        file_names: Option<Vec<serde::de::IgnoredAny>>,
        file_infos: Option<Vec<serde::de::IgnoredAny>>,
    }
    let Ok(doc) = serde_json::from_slice::<BuildInfo>(&raw) else {
        return false;
    };
    doc.version.starts_with(|c: char| c.is_ascii_digit())
        && (doc.root.is_some() || (doc.file_names.is_some() && doc.file_infos.is_some()))
}

fn inspect(root: &Path, path: &Path) -> Option<Candidate> {
    let (kind, source) = source_for(path)?;
    if !source.starts_with(root)
        || !path.starts_with(root)
        || path.as_os_str().encode_wide().count() >= 260
    {
        return None;
    }
    let _source = open_regular(&source, FILE_SHARE_READ)?;
    let mut f = open_regular(path, FILE_SHARE_NONE)?;
    let identity = identity(&f)?;
    let bytes = f.metadata().ok()?.len();
    recognized(&mut f, kind, bytes).then(|| Candidate {
        path: path.to_owned(),
        root: root.to_owned(),
        kind,
        bytes,
        identity,
    })
}

pub fn scan(root: &Path, cancel: &AtomicBool) -> Result<Scan, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(Scan {
            cancelled: true,
            ..Scan::default()
        });
    }
    let _locks =
        lock_chain(root).ok_or("请选择本地磁盘上的项目目录，跳过链接、环境和受保护目录")?;
    if !is_project(root) {
        return Err("未识别到项目，请选择包含 .py、tsconfig.json 或项目配置的目录".into());
    }
    let mut out = Scan::default();
    let mut budget = MAX_ENTRIES;
    visit(root, root, cancel, &mut budget, 0, &mut out);
    out.items
        .sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    Ok(out)
}

fn visit(
    root: &Path,
    dir: &Path,
    cancel: &AtomicBool,
    budget: &mut usize,
    depth: usize,
    out: &mut Scan,
) {
    let Ok(entries) = dir.read_dir() else {
        out.skipped += 1;
        return;
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            return;
        }
        if *budget == 0 || out.items.len() >= MAX_ITEMS {
            out.truncated = true;
            return;
        }
        *budget -= 1;
        let Ok(entry) = entry else {
            out.skipped += 1;
            continue;
        };
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            out.skipped += 1;
            continue;
        };
        if meta.file_attributes() & BLOCKED != 0 {
            out.skipped += 1;
        } else if meta.is_dir() {
            if excluded(&path) {
                continue;
            }
            if depth >= MAX_DEPTH {
                out.truncated = true;
                continue;
            }
            let Some(_lock) = lock_dir(&path) else {
                out.skipped += 1;
                continue;
            };
            visit(root, &path, cancel, budget, depth + 1, out);
        } else if source_for(&path).is_some() {
            if let Some(item) = inspect(root, &path) {
                out.items.push(item);
            } else {
                out.skipped += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Fixture(PathBuf);
    impl Fixture {
        fn project() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "deskling-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("pyproject.toml"), "[project]").unwrap();
            Self(path)
        }
        fn cache(&self, dir: &str, name: &str) -> PathBuf {
            let root = self.0.join(dir);
            let sub = root.join("__pycache__");
            fs::create_dir_all(&sub).unwrap();
            fs::write(root.join(format!("{name}.py")), "print(42)").unwrap();
            let file = sub.join(format!("{name}.cpython-312.pyc"));
            let mut data = [0u8; 20];
            data[..4].copy_from_slice(b"\xcb\x0d\r\n");
            data[16] = 0xe3;
            fs::write(&file, data).unwrap();
            file
        }
        fn scan(&self) -> Scan {
            scan(&self.0, &AtomicBool::new(false)).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            // create_dir above must have created this test-owned directory.
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            assert!(
                self.0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("deskling-test-")
            );
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn requires_real_cache_format_and_source_in_project() {
        let f = Fixture::project();
        let good = f.cache("示例", "hello");
        f.cache("target", "target");
        f.cache("test/.venv", "internal");
        f.cache("node_modules/dep", "dep");
        f.cache("virtual", "inside");
        fs::write(f.0.join("virtual/pyvenv.cfg"), "home = .").unwrap();
        fs::copy(&good, good.with_file_name("missing.cpython-312.pyc")).unwrap();
        fs::write(f.cache("src", "invalid"), "user file").unwrap();
        fs::write(f.0.join("tsconfig.json"), "{}").unwrap();
        let ts = f.0.join("tsconfig.tsbuildinfo");
        fs::write(&ts, br#"{"root":[1],"version":"5.7.3"}"#).unwrap();
        fs::write(f.0.join("tsconfig.dev.json"), "{}").unwrap();
        fs::write(f.0.join("tsconfig.dev.tsbuildinfo"), "text").unwrap();
        let result = f.scan();
        assert_eq!(result.items.len(), 2);
        assert_eq!(result.items[0].path, ts);
        assert_eq!(result.items[1].path, good);
        assert_eq!(result.skipped, 4); // two invalid formats, orphan bytecode, and the venv
        assert!(!result.truncated);
    }

    #[test]
    fn review_is_opt_in_and_survives_character_switches() {
        use crate::{
            portrait::Character,
            state::{Model, Tab},
        };
        let f = Fixture::project();
        for i in 0..5 {
            f.cache("src", &format!("sample_{i}"));
        }
        let mut model = Model {
            tab: Tab::Clean,
            ..Default::default()
        };
        model.clean.scan(f.0.clone());
        let start = std::time::Instant::now();
        while !model.clean.poll() {
            assert!(start.elapsed() < std::time::Duration::from_secs(8));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(model.clean.list.len(), 5);
        assert_eq!(model.clean.selected().count(), 0);
        model.clean.checked[1] = true;
        model.clean.page(1);
        model.tab = Tab::Looks;
        model.settings.who = Character::Juzi;
        model.tab = Tab::Clean;
        let fonts = crate::paint::Fonts::load().unwrap();
        let mut portrait = crate::portrait::Portrait::load();
        let mut panel = crate::panel::Panel::default();
        assert_eq!(model.clean.offset, 4);
        model.clean.page(-1);
        let frame = panel.paint(&fonts, &mut portrait, &model, 1.);
        crate::test_image(&frame, "review");
        assert_eq!(model.clean.selected().count(), 1);
        assert_eq!(panel.click(44, 155), Some(crate::panel::Action::Check(0)));
        assert_eq!(
            panel.click(205, 155),
            Some(crate::panel::Action::Detail(Some(0)))
        );
        assert_eq!(panel.click(300, 385), Some(crate::panel::Action::Review));
        assert!(model.clean.list.iter().all(|c| c.path.is_file()));
    }

    #[test]
    fn rejects_broad_roots_and_cancelled_scans() {
        let f = Fixture::project();
        let cache = f.cache("target", "a");
        f.cache("Desktop", "loose");
        assert!(scan(&f.0.join("Desktop"), &AtomicBool::new(false)).is_err());
        assert!(scan(&f.0.join("target"), &AtomicBool::new(false)).is_err());
        assert!(scan(Path::new("C:\\"), &AtomicBool::new(false)).is_err());
        assert!(scan(Path::new(r"\\server\share"), &AtomicBool::new(false)).is_err());
        let stopped = scan(&f.0, &AtomicBool::new(true)).unwrap();
        assert!(stopped.items.is_empty() && stopped.cancelled && cache.exists());
    }

    #[test]
    fn skips_busy_and_multiply_linked_files() {
        let f = Fixture::project();
        let a = f.cache("src", "busy");
        let b = f.cache("src", "linked");
        let _held = File::open(&a).unwrap();
        fs::hard_link(&b, f.0.join("hard-link")).unwrap();
        assert!(f.scan().items.is_empty());
    }

    #[test]
    fn disappearing_source_or_edited_cache_invalidates_review() {
        let f = Fixture::project();
        let code = f.0.join("src/a.py");
        let path = f.cache("src", "a");
        let before = &f.scan().items[0];
        let mut edited = fs::read(&path).unwrap();
        edited.push(1);
        fs::write(&path, edited).unwrap();
        let after = &f.scan().items[0];
        assert!(recycle::prepare(before).is_none());
        assert!(recycle::prepare(after).is_some());
        fs::rename(&code, code.with_extension("old")).unwrap();
        assert!(recycle::prepare(after).is_none());
        assert!(path.exists());
    }

    #[test]
    fn budget_and_cancellation_leave_original_content() {
        let f = Fixture::project();
        let path = f.cache("src", "a");
        let mut out = Scan::default();
        visit(&f.0, &f.0, &AtomicBool::new(false), &mut 0, 0, &mut out);
        assert!(out.truncated && out.items.is_empty());
        let items = f.scan().items;
        assert_eq!(items.len(), 1);
        let result = recycle(&items, &AtomicBool::new(true)).unwrap();
        assert!(result.cancelled && result.moved == 0 && path.exists());
    }

    #[test]
    fn rechecks_identity_and_refuses_non_recycling_shell_requests() {
        let f = Fixture::project();
        let a = f.cache("src", "a");
        let item = &f.scan().items[0];
        let flags = windows::Win32::UI::Shell::TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;
        assert!(recycle::prepare(item).is_some());
        assert!(!recycle::can_recycle(0, item, a.to_str().unwrap()));
        assert!(!recycle::can_recycle(flags, item, "other"));
        assert!(recycle::can_recycle(flags, item, a.to_str().unwrap()));
        let lock = File::open(&a).unwrap();
        assert!(recycle::prepare(item).is_none());
        drop(lock);
        fs::rename(&a, a.with_extension("saved")).unwrap();
        f.cache("src", "a");
        assert!(recycle::prepare(item).is_none());
        assert!(!recycle::can_recycle(flags, item, a.to_str().unwrap()));
    }
}
