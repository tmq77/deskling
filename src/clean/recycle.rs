//! One shell operation per confirmed file, so a rejected item cannot affect its neighbours.
use super::{Candidate, Report, identity, inspect, lock_chain, open_regular, source_for};
use std::{
    fs::File,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::{
    Foundation::E_ABORT,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    },
    UI::Shell::*,
};
use windows_core::{HRESULT, HSTRING, PCWSTR, Ref, implement};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

fn unchanged(item: &Candidate) -> Option<File> {
    let f = open_regular(&item.path, FILE_SHARE_READ | FILE_SHARE_DELETE)?;
    (identity(&f)? == item.identity && f.metadata().ok()?.len() == item.bytes).then_some(f)
}

pub(super) fn prepare(item: &Candidate) -> Option<Vec<File>> {
    let parent = item.path.parent()?;
    if !parent.starts_with(&item.root) {
        return None;
    }
    let mut locks = lock_chain(parent)?;
    // Repeat the exclusive open, content check, and file ID comparison after confirmation.
    if &inspect(&item.root, &item.path)? != item {
        return None;
    }
    let (_, source) = source_for(&item.path)?;
    locks.push(open_regular(&source, FILE_SHARE_READ)?);
    locks.push(unchanged(item)?);
    Some(locks)
}

pub fn recycle(items: &[Candidate], cancel: &AtomicBool) -> Result<Report, String> {
    let mut report = Report::default();
    if items.is_empty() || cancel.load(Ordering::Relaxed) {
        report.cancelled = cancel.load(Ordering::Relaxed);
        return Ok(report);
    }
    // SAFETY: the worker uses one STA, with a matching CoUninitialize on this thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|_| "Windows 回收站不可用，未执行清理")?;
    for item in items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(_locks) = prepare(item)
            && send_to_bin(item, cancel).unwrap_or(false)
        {
            report.moved += 1;
        } else {
            report.skipped += 1;
        }
    }
    report.cancelled = cancel.load(Ordering::Relaxed);
    unsafe { CoUninitialize() };
    Ok(report)
}

fn send_to_bin(item: &Candidate, cancel: &AtomicBool) -> windows_core::Result<bool> {
    let path = HSTRING::from(item.path.as_os_str());
    let moved = Arc::new(AtomicBool::new(false));
    let guard: IFileOperationProgressSink = RecycleOnly {
        item: item.clone(),
        moved: moved.clone(),
    }
    .into();
    // SAFETY: caller initialized COM. The item, callback and locks outlive PerformOperations.
    unsafe {
        let source: IShellItem = SHCreateItemFromParsingName(&path, None)?;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.SetOperationFlags(
            FOFX_RECYCLEONDELETE
                | FOFX_ADDUNDORECORD
                | FOFX_EARLYFAILURE
                | FOF_NOERRORUI
                | FOF_NO_CONNECTED_ELEMENTS
                | FOF_NORECURSION
                | FOF_SILENT
                | FOF_WANTNUKEWARNING,
        )?;
        op.DeleteItem(&source, &guard)?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        op.PerformOperations()?;
        Ok(!op.GetAnyOperationsAborted()?.as_bool() && moved.load(Ordering::Relaxed))
    }
}

#[implement(IFileOperationProgressSink)]
struct RecycleOnly {
    item: Candidate,
    moved: Arc<AtomicBool>,
}

pub(super) fn can_recycle(flags: u32, expected: &Candidate, path: &str) -> bool {
    flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0
        && expected
            .path
            .to_str()
            .is_some_and(|p| p.eq_ignore_ascii_case(path))
        && unchanged(expected).is_some()
}

type Item<'a> = Ref<'a, IShellItem>;
type Status = windows_core::Result<()>;

// Only the operation the user confirmed is permitted. The shell can change its
// decision about recycling before execution, so flags on SetOperationFlags alone
// are insufficient. Never automatically answer yes to a destruction prompt.
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Item) -> Status {
        // SAFETY: the borrowed shell item lives for this callback and GetDisplayName
        // returns a single COM-owned allocation to free after copying its contents.
        let path = unsafe {
            let name = item.ok()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            path
        };
        if path.is_ok_and(|p| can_recycle(flags, &self.item, &p)) {
            Ok(())
        } else {
            Err(E_ABORT.into())
        }
    }
    fn PostDeleteItem(&self, _: u32, _: Item, hr: HRESULT, recycled: Item) -> Status {
        // The shell supplies the new item only when it really reached the Recycle Bin.
        self.moved
            .store(hr.is_ok() && !recycled.is_null(), Ordering::Relaxed);
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Status {
        Err(E_ABORT.into())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Status {
        Err(E_ABORT.into())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Status {
        Err(E_ABORT.into())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Status {
        Err(E_ABORT.into())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Status {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Status {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Status {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> Status {
        Ok(())
    }
    fn StartOperations(&self) -> Status {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Status {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Status {
        Ok(())
    }
    fn ResetTimer(&self) -> Status {
        Ok(())
    }
    fn PauseTimer(&self) -> Status {
        Ok(())
    }
    fn ResumeTimer(&self) -> Status {
        Ok(())
    }
}
