//! Windows pinned-handle directory traversal and file-index-verified reads for bundle uploads.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    ptr,
};

use anyhow::{Context, Result, bail};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE,
            OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_FILE_IS_A_DIRECTORY,
            STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_INVALID, STATUS_OBJECT_NAME_NOT_FOUND,
            STATUS_SUCCESS, UNICODE_STRING,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo,
            FileFullDirectoryRestartInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            SYNCHRONIZE,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

use super::{
    BundleCollector, LocalFile, MAX_WALK_DEPTH, WalkMode, is_local_only_name, read_exact_size,
    validate_segment,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(test, derive(Default))]
pub(super) struct FileIdentity {
    volume_serial_number: u32,
    file_index: u64,
    size: u64,
}

struct HandleInfo {
    attributes: u32,
    identity: FileIdentity,
}

pub(super) struct BundleRoot {
    dir_handle: File,
    display_path: PathBuf,
}

impl BundleRoot {
    pub(super) fn open(directory: &Path) -> Result<Self> {
        let target: PathBuf = directory.components().collect();
        let dir_handle = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&target)
            .map_err(|_| {
                anyhow::anyhow!("build output {} is not a directory", directory.display())
            })?;
        let info = handle_info(&dir_handle)
            .with_context(|| format!("could not inspect build output {}", directory.display()))?;
        if is_reparse_point(info.attributes) {
            bail!("build output {} must not be a symlink", directory.display());
        }
        if !is_directory(info.attributes) {
            bail!("build output {} is not a directory", directory.display());
        }
        Ok(Self {
            dir_handle,
            display_path: directory.to_path_buf(),
        })
    }

    pub(super) fn collect_files(&self) -> Result<Vec<LocalFile>> {
        self.collect_with_mode(WalkMode::SkipSpecial)
    }

    pub(super) fn collect_files_strict(&self) -> Result<Vec<LocalFile>> {
        self.collect_with_mode(WalkMode::RejectSpecial)
    }

    fn collect_with_mode(&self, mode: WalkMode) -> Result<Vec<LocalFile>> {
        let mut collector = BundleCollector::new();
        let mut segments = Vec::new();
        walk_dir(
            &self.dir_handle,
            &self.display_path,
            &mut segments,
            &mut collector,
            mode,
        )?;
        collector.finish(&self.display_path)
    }

    pub(super) fn read_verified(&self, local: &LocalFile) -> Result<Vec<u8>> {
        let (leaf, parents) = local
            .segments
            .split_last()
            .with_context(|| format!("build output path {} is empty", local.manifest.path))?;

        let mut owned_parent: Option<File> = None;
        for segment in parents {
            let parent = owned_parent.as_ref().unwrap_or(&self.dir_handle);
            let mut seg_utf16: Vec<u16> = segment.encode_utf16().collect();
            let next = open_relative_dir(parent, &mut seg_utf16)
                .map_err(ntstatus_to_io_error)
                .with_context(|| {
                    format!(
                        "could not open build directory for {} without following symlinks",
                        local.manifest.path
                    )
                })?;
            let info = handle_info(&next).with_context(|| {
                format!(
                    "could not inspect build directory for {}",
                    local.manifest.path
                )
            })?;
            if is_reparse_point(info.attributes) || !is_directory(info.attributes) {
                bail!(
                    "build directory for {} is not a regular directory",
                    local.manifest.path
                );
            }
            owned_parent = Some(next);
        }

        let parent = owned_parent.as_ref().unwrap_or(&self.dir_handle);
        let mut leaf_utf16: Vec<u16> = leaf.encode_utf16().collect();
        let file = open_relative_file(parent, &mut leaf_utf16)
            .map_err(ntstatus_to_io_error)
            .with_context(|| {
                format!(
                    "could not open build file {} without following symlinks",
                    local.manifest.path
                )
            })?;
        let info = handle_info(&file)
            .with_context(|| format!("could not inspect build file {}", local.manifest.path))?;
        if is_reparse_point(info.attributes) || !is_regular_file(info.attributes) {
            bail!(
                "build file {} is no longer a regular file",
                local.manifest.path
            );
        }
        if info.identity != local.identity {
            bail!(
                "build file {} changed between presign and upload",
                local.manifest.path
            );
        }
        read_exact_size(file, local.identity.size, &local.manifest.path)
    }
}

fn is_reparse_point(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn is_directory(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY != 0
}

fn is_regular_file(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)
        == 0
}

fn is_dot_or_dotdot(name: &[u16]) -> bool {
    name == [u16::from(b'.')] || name == [u16::from(b'.'), u16::from(b'.')]
}

fn handle_info(file: &File) -> io::Result<HandleInfo> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file.as_raw_handle()` is a live OS handle owned by `file` and `info` is valid for
    // writes.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let file_index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
    Ok(HandleInfo {
        attributes: info.dwFileAttributes,
        identity: FileIdentity {
            volume_serial_number: info.dwVolumeSerialNumber,
            file_index,
            size,
        },
    })
}

fn ntstatus_to_io_error(status: i32) -> io::Error {
    // SAFETY: `RtlNtStatusToDosError` is a pure status-code mapping function.
    let dos = unsafe { RtlNtStatusToDosError(status) };
    io::Error::from_raw_os_error(dos as i32)
}

fn open_relative(
    parent: &File,
    name_utf16: &mut [u16],
    desired_access: u32,
    create_options: u32,
) -> Result<File, i32> {
    let byte_len = name_utf16
        .len()
        .checked_mul(std::mem::size_of::<u16>())
        .and_then(|len| u16::try_from(len).ok())
        .ok_or(STATUS_OBJECT_NAME_INVALID)?;
    let unicode_name = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: name_utf16.as_mut_ptr(),
    };
    let object_attributes = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &unicode_name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut io_status = IO_STATUS_BLOCK::default();
    let mut handle: HANDLE = INVALID_HANDLE_VALUE;
    let share_access = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    // SAFETY: `parent` is a valid open directory handle, `unicode_name` points to the live
    // `name_utf16` slice for the duration of the syscall, and all out-pointers are valid.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            desired_access,
            &object_attributes,
            &mut io_status,
            ptr::null(),
            0,
            share_access,
            FILE_OPEN,
            create_options,
            ptr::null(),
            0,
        )
    };
    if status != STATUS_SUCCESS {
        return Err(status);
    }
    // SAFETY: `NtCreateFile` returned `STATUS_SUCCESS`, transferring ownership of a valid handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn open_relative_dir(parent: &File, name_utf16: &mut [u16]) -> Result<File, i32> {
    open_relative(
        parent,
        name_utf16,
        FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_DIRECTORY_FILE
            | FILE_OPEN_REPARSE_POINT
            | FILE_OPEN_FOR_BACKUP_INTENT
            | FILE_SYNCHRONOUS_IO_NONALERT,
    )
}

fn open_relative_file(parent: &File, name_utf16: &mut [u16]) -> Result<File, i32> {
    open_relative(
        parent,
        name_utf16,
        FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )
}

fn read_dir_entries(dir: &File) -> io::Result<Vec<(Vec<u16>, u32)>> {
    let mut entries = Vec::new();
    let mut buf = vec![0_u64; 4096];
    let buf_bytes = (buf.len() * std::mem::size_of::<u64>()) as u32;
    let mut class = FileFullDirectoryRestartInfo;

    loop {
        // SAFETY: `dir.as_raw_handle()` is a live directory handle and `buf` is a valid,
        // 8-byte-aligned writable buffer of `buf_bytes` bytes.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                dir.as_raw_handle(),
                class,
                buf.as_mut_ptr().cast(),
                buf_bytes,
            )
        };
        class = FileFullDirectoryInfo;
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32)
                || err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32)
            {
                break;
            }
            return Err(err);
        }

        let base = buf.as_ptr().cast::<u8>();
        let mut offset: usize = 0;
        loop {
            let remaining = (buf_bytes as usize).saturating_sub(offset);
            if remaining < std::mem::size_of::<FILE_FULL_DIR_INFO>() {
                break;
            }
            // SAFETY: `offset + size_of::<FILE_FULL_DIR_INFO>() <= buf_bytes` is checked above.
            let entry =
                unsafe { ptr::read_unaligned(base.add(offset).cast::<FILE_FULL_DIR_INFO>()) };
            let name_bytes = entry.FileNameLength as usize;
            let name_offset = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
            if offset
                .checked_add(name_offset)
                .and_then(|start| start.checked_add(name_bytes))
                .is_none_or(|end| end > buf_bytes as usize)
                || !name_bytes.is_multiple_of(2)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid directory entry from GetFileInformationByHandleEx",
                ));
            }
            let unit_count = name_bytes / 2;
            let mut name_utf16 = Vec::with_capacity(unit_count);
            // SAFETY: `offset + name_offset + name_bytes <= buf_bytes` was verified above.
            let name_src = unsafe { base.add(offset + name_offset) };
            for i in 0..unit_count {
                // SAFETY: `i * 2 + 2 <= name_bytes` stays within the initialized entry name.
                let unit = unsafe { ptr::read_unaligned(name_src.add(i * 2).cast::<u16>()) };
                name_utf16.push(unit);
            }
            if !is_dot_or_dotdot(&name_utf16) {
                entries.push((name_utf16, entry.FileAttributes));
            }
            if entry.NextEntryOffset == 0 {
                break;
            }
            offset = match offset.checked_add(entry.NextEntryOffset as usize) {
                Some(next) if next > offset && next < buf_bytes as usize => next,
                _ => break,
            };
        }
    }
    Ok(entries)
}

fn walk_dir(
    dir: &File,
    root_display: &Path,
    segments: &mut Vec<String>,
    collector: &mut BundleCollector,
    mode: WalkMode,
) -> Result<()> {
    let entries = read_dir_entries(dir)
        .with_context(|| format!("could not scan {}", root_display.display()))?;
    for (mut name_utf16, attributes) in entries {
        let os_name = OsString::from_wide(&name_utf16);
        if segments.is_empty() && is_local_only_name(&os_name) {
            continue;
        }
        if is_reparse_point(attributes) {
            if mode == WalkMode::RejectSpecial {
                bail!(
                    "build output {} contains unsupported non-regular entry",
                    root_display.display()
                );
            }
            continue;
        }
        if is_directory(attributes) {
            if segments.len() >= MAX_WALK_DEPTH {
                bail!(
                    "build output {} exceeds maximum directory depth of {MAX_WALK_DEPTH}",
                    root_display.display()
                );
            }
            let child_dir = match open_relative_dir(dir, &mut name_utf16) {
                Ok(child) => child,
                Err(STATUS_OBJECT_NAME_NOT_FOUND | STATUS_NOT_A_DIRECTORY)
                    if mode == WalkMode::SkipSpecial =>
                {
                    continue;
                }
                Err(status) => {
                    return Err(anyhow::Error::from(ntstatus_to_io_error(status))
                        .context(format!("could not scan {}", root_display.display())));
                }
            };
            let info = handle_info(&child_dir)
                .with_context(|| format!("could not inspect {}", root_display.display()))?;
            if is_reparse_point(info.attributes) || !is_directory(info.attributes) {
                if mode == WalkMode::RejectSpecial {
                    bail!(
                        "build output {} contains unsupported non-regular entry",
                        root_display.display()
                    );
                }
                continue;
            }
            let segment = validate_segment(&os_name, root_display)?;
            segments.push(segment);
            let result = walk_dir(&child_dir, root_display, segments, collector, mode);
            segments.pop();
            result?;
        } else if is_regular_file(attributes) {
            let file = match open_relative_file(dir, &mut name_utf16) {
                Ok(file) => file,
                Err(STATUS_OBJECT_NAME_NOT_FOUND | STATUS_FILE_IS_A_DIRECTORY)
                    if mode == WalkMode::SkipSpecial =>
                {
                    continue;
                }
                Err(status) => {
                    return Err(anyhow::Error::from(ntstatus_to_io_error(status))
                        .context(format!("could not inspect {}", root_display.display())));
                }
            };
            let info = handle_info(&file)
                .with_context(|| format!("could not inspect {}", root_display.display()))?;
            if is_reparse_point(info.attributes) || !is_regular_file(info.attributes) {
                if mode == WalkMode::RejectSpecial {
                    bail!(
                        "build output {} contains unsupported non-regular entry",
                        root_display.display()
                    );
                }
                continue;
            }
            let segment = validate_segment(&os_name, root_display)?;
            let mut file_segments = segments.clone();
            file_segments.push(segment);
            collector.push(file_segments, info.identity.size, info.identity)?;
        } else if mode == WalkMode::RejectSpecial {
            bail!(
                "build output {} contains unsupported non-regular entry",
                root_display.display()
            );
        }
    }
    Ok(())
}
