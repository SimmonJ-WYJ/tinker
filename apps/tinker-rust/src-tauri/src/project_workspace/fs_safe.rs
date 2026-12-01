//! 仅受信任项目目录内的 Unix FD 安全文件操作；全程禁止跟随符号链接。
use crate::run_types::RunError;
use std::{
    ffi::CString,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::ffi::OsStrExt,
    path::Path,
};

const PROTECTED_SEGMENTS: [&str; 6] = [".git", ".agents", ".codex", ".aws", ".ssh", ".env"];

pub(super) fn is_protected_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    PROTECTED_SEGMENTS.contains(&lower.as_str()) || lower.starts_with(".env.")
}

pub(super) fn open_root(
    path: &Path,
    expected_dev: u64,
    expected_ino: u64,
) -> Result<OwnedFd, RunError> {
    let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| RunError::UnsafePath)?;
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(RunError::UnsafePath);
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let st = fstat_fd(&owned)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR
        || (st.st_dev as u64) != expected_dev
        || st.st_ino != expected_ino
    {
        return Err(RunError::UnsafePath);
    }
    Ok(owned)
}

pub(super) fn open_parent_dir(
    root: &Path,
    expected_dev: u64,
    expected_ino: u64,
    segments: &[&str],
) -> Result<OwnedFd, RunError> {
    let mut dir = open_root(root, expected_dev, expected_ino)?;
    for seg in segments {
        let c_seg = CString::new(*seg).map_err(|_| RunError::ToolArguments)?;
        let next = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                c_seg.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if next < 0 {
            return Err(RunError::ToolFailed);
        }
        dir = unsafe { OwnedFd::from_raw_fd(next) };
    }
    Ok(dir)
}

pub(super) fn read_verified_file(
    root: &Path,
    expected_dev: u64,
    expected_ino: u64,
    parts: &[&str],
    max_bytes: usize,
) -> Result<(OwnedFd, u64, u64, u32, Vec<u8>), RunError> {
    let (parent_parts, leaf) = parts.split_at(parts.len() - 1);
    let parent = open_parent_dir(root, expected_dev, expected_ino, parent_parts)?;
    let c_leaf = CString::new(leaf[0]).map_err(|_| RunError::ToolArguments)?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_leaf.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(RunError::ToolFailed);
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let st = fstat_fd(&owned)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG || st.st_nlink != 1 || st.st_size < 0 {
        return Err(RunError::UnsafePath);
    }
    if st.st_size as usize > max_bytes {
        return Err(RunError::ToolLimit);
    }
    let dup_fd = unsafe { libc::fcntl(owned.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup_fd < 0 {
        return Err(RunError::ToolFailed);
    }
    let mut file = unsafe { std::fs::File::from_raw_fd(dup_fd) };
    let mut bytes = Vec::with_capacity((st.st_size as usize).min(max_bytes));
    (&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| RunError::ToolFailed)?;
    if bytes.len() > max_bytes {
        return Err(RunError::ToolLimit);
    }
    Ok((
        parent,
        st.st_dev as u64,
        st.st_ino,
        u32::from(st.st_mode),
        bytes,
    ))
}

pub(super) fn list_directory(
    root: &Path,
    expected_dev: u64,
    expected_ino: u64,
    path: &str,
    parts: &[&str],
    max_result_bytes: usize,
) -> Result<String, RunError> {
    let dir = open_parent_dir(root, expected_dev, expected_ino, parts)?;
    let dup_fd = unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup_fd < 0 {
        return Err(RunError::ToolFailed);
    }
    let dir_ptr = unsafe { libc::fdopendir(dup_fd) };
    if dir_ptr.is_null() {
        unsafe { libc::close(dup_fd) };
        return Err(RunError::ToolFailed);
    }
    struct DirGuard(*mut libc::DIR);
    impl Drop for DirGuard {
        fn drop(&mut self) {
            unsafe { libc::closedir(self.0) };
        }
    }
    let guard = DirGuard(dir_ptr);
    let mut entries = Vec::new();
    loop {
        let ent = unsafe { libc::readdir(guard.0) };
        if ent.is_null() {
            break;
        }
        let name_bytes = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) }.to_bytes();
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            continue;
        };
        if matches!(name, "." | "..") || is_protected_segment(name) || name.contains('/') {
            continue;
        }
        let Ok(c_name) = CString::new(name) else {
            continue;
        };
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let rc = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                c_name.as_ptr(),
                st.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            continue;
        }
        let st = unsafe { st.assume_init() };
        let kind = st.st_mode & libc::S_IFMT;
        if kind == libc::S_IFREG && st.st_nlink == 1 {
            entries.push(if path.is_empty() {
                name.to_string()
            } else {
                format!("{path}/{name}")
            });
        } else if kind == libc::S_IFDIR {
            entries.push(if path.is_empty() {
                format!("{name}/")
            } else {
                format!("{path}/{name}/")
            });
        }
    }
    entries.sort();
    let joined = entries.join("\n");
    if joined.len() > max_result_bytes {
        return Err(RunError::ToolLimit);
    }
    Ok(joined)
}

pub(super) fn atomic_replace_file(
    parent: &OwnedFd,
    leaf: &str,
    tmp_name: &str,
    expected_dev: u64,
    expected_ino: u64,
    mode: u32,
    bytes: &[u8],
) -> Result<(), RunError> {
    let c_leaf = CString::new(leaf).map_err(|_| RunError::ToolArguments)?;
    let c_tmp = CString::new(tmp_name).map_err(|_| RunError::ToolFailed)?;
    let tmp_fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            (mode & 0o777) as libc::c_uint,
        )
    };
    if tmp_fd < 0 {
        return Err(RunError::ToolFailed);
    }
    let write_res = (|| -> Result<(), RunError> {
        let mut tmp_file = unsafe { std::fs::File::from_raw_fd(tmp_fd) };
        tmp_file
            .write_all(bytes)
            .map_err(|_| RunError::ToolFailed)?;
        tmp_file.sync_all().map_err(|_| RunError::ToolFailed)?;
        drop(tmp_file);

        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let rc = unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                c_leaf.as_ptr(),
                st.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            return Err(RunError::ToolFailed);
        }
        let st = unsafe { st.assume_init() };
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG
            || st.st_nlink != 1
            || (st.st_dev as u64) != expected_dev
            || st.st_ino != expected_ino
        {
            return Err(RunError::UnsafePath);
        }
        if unsafe {
            libc::renameat(
                parent.as_raw_fd(),
                c_tmp.as_ptr(),
                parent.as_raw_fd(),
                c_leaf.as_ptr(),
            )
        } != 0
        {
            return Err(RunError::ToolFailed);
        }
        if unsafe { libc::fsync(parent.as_raw_fd()) } != 0 {
            return Err(RunError::StoreIo);
        }
        Ok(())
    })();
    if write_res.is_err() {
        unsafe {
            libc::unlinkat(parent.as_raw_fd(), c_tmp.as_ptr(), 0);
        }
    }
    write_res
}

fn fstat_fd(fd: &OwnedFd) -> Result<libc::stat, RunError> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(RunError::UnsafePath);
    }
    Ok(unsafe { st.assume_init() })
}

pub fn directory_dev_ino(path: &Path) -> Result<(u64, u64), RunError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path).map_err(|_| RunError::UnsafePath)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(RunError::UnsafePath);
        }
        Ok((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    Err(RunError::ToolUnsupported)
}
