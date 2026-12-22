//! Unix `openat(2)` directory pinning and inode-verified file reads for bundle uploads.

use std::{
    ffi::{CString, OsStr},
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use rustix::{
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, statat},
    io::Errno,
};

use super::{
    BundleCollector, LocalFile, MAX_WALK_DEPTH, WalkMode, is_local_only_name, read_exact_size,
    validate_segment,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(test, derive(Default))]
pub(super) struct FileIdentity {
    dev: u64,
    ino: u64,
    size: u64,
}

pub(super) struct BundleRoot {
    dir_fd: OwnedFd,
    display_path: PathBuf,
}

impl BundleRoot {
    pub(super) fn open(directory: &Path) -> Result<Self> {
        let target = normalize_root_target(directory);
        let dir_fd = openat(
            CWD,
            target,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|err| match err {
            Errno::LOOP => {
                anyhow::anyhow!("build output {} must not be a symlink", directory.display())
            }
            Errno::NOTDIR | Errno::NOENT => {
                anyhow::anyhow!("build output {} is not a directory", directory.display())
            }
            other => anyhow::Error::from(other).context(format!(
                "could not open build output {}",
                directory.display()
            )),
        })?;
        Ok(Self {
            dir_fd,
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
            self.dir_fd.as_fd(),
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

        let mut owned_parent: Option<OwnedFd> = None;
        for segment in parents {
            let parent_fd = owned_parent
                .as_ref()
                .map_or_else(|| self.dir_fd.as_fd(), AsFd::as_fd);
            let next = openat(
                parent_fd,
                segment.as_str(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .with_context(|| {
                format!(
                    "could not open build directory for {} without following symlinks",
                    local.manifest.path
                )
            })?;
            owned_parent = Some(next);
        }

        let parent_fd = owned_parent
            .as_ref()
            .map_or_else(|| self.dir_fd.as_fd(), AsFd::as_fd);
        let file_fd = openat(
            parent_fd,
            leaf.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .with_context(|| {
            format!(
                "could not open build file {} without following symlinks",
                local.manifest.path
            )
        })?;

        let file = File::from(file_fd);
        let metadata = file
            .metadata()
            .with_context(|| format!("could not inspect build file {}", local.manifest.path))?;
        if !metadata.is_file() {
            bail!(
                "build file {} is no longer a regular file",
                local.manifest.path
            );
        }
        let actual = FileIdentity {
            dev: metadata.dev(),
            ino: metadata.ino(),
            size: metadata.len(),
        };
        if actual != local.identity {
            bail!(
                "build file {} changed between presign and upload",
                local.manifest.path
            );
        }

        read_exact_size(file, local.identity.size, &local.manifest.path)
    }
}

fn normalize_root_target(path: &Path) -> &Path {
    let mut bytes = path.as_os_str().as_bytes();
    loop {
        let before = bytes.len();
        while bytes.len() > 1 && bytes.ends_with(b"/") {
            bytes = &bytes[..bytes.len() - 1];
        }
        if bytes.len() > 2 && bytes.ends_with(b"/.") {
            bytes = &bytes[..bytes.len() - 2];
        } else if bytes == b"/." {
            bytes = b"/";
        }
        if bytes.len() == before {
            break;
        }
    }
    Path::new(OsStr::from_bytes(bytes))
}

fn read_dir_entries(dir_fd: BorrowedFd<'_>) -> Result<Vec<(CString, FileType)>> {
    let mut dir = Dir::read_from(dir_fd)?;
    let mut entries = Vec::new();
    for entry in &mut dir {
        let entry = entry?;
        let name = entry.file_name();
        if name == c"." || name == c".." {
            continue;
        }
        entries.push((name.to_owned(), entry.file_type()));
    }
    Ok(entries)
}

fn walk_dir(
    dir_fd: BorrowedFd<'_>,
    root_display: &Path,
    segments: &mut Vec<String>,
    collector: &mut BundleCollector,
    mode: WalkMode,
) -> Result<()> {
    let entries = read_dir_entries(dir_fd)
        .with_context(|| format!("could not scan {}", root_display.display()))?;
    for (name, file_type) in entries {
        let os_name = OsStr::from_bytes(name.as_bytes());
        if segments.is_empty() && is_local_only_name(os_name) {
            continue;
        }
        let resolved_type = match file_type {
            FileType::Unknown => match statat(dir_fd, &name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                Err(Errno::NOENT) if mode == WalkMode::SkipSpecial => continue,
                Err(err) => {
                    return Err(anyhow::Error::from(err)
                        .context(format!("could not scan {}", root_display.display())));
                }
            },
            known => known,
        };
        match resolved_type {
            FileType::Directory => {
                if segments.len() >= MAX_WALK_DEPTH {
                    bail!(
                        "build output {} exceeds maximum directory depth of {MAX_WALK_DEPTH}",
                        root_display.display()
                    );
                }
                let child_fd = match openat(
                    dir_fd,
                    &name,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                ) {
                    Ok(fd) => fd,
                    Err(Errno::LOOP | Errno::NOTDIR | Errno::NOENT)
                        if mode == WalkMode::SkipSpecial =>
                    {
                        continue;
                    }
                    Err(err) => {
                        return Err(anyhow::Error::from(err)
                            .context(format!("could not scan {}", root_display.display())));
                    }
                };
                let segment = validate_segment(os_name, root_display)?;
                segments.push(segment);
                let result = walk_dir(child_fd.as_fd(), root_display, segments, collector, mode);
                segments.pop();
                result?;
            }
            FileType::RegularFile => {
                let file_fd = match openat(
                    dir_fd,
                    &name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                ) {
                    Ok(fd) => fd,
                    Err(Errno::LOOP | Errno::NOENT) if mode == WalkMode::SkipSpecial => continue,
                    Err(err) => {
                        return Err(anyhow::Error::from(err)
                            .context(format!("could not inspect {}", root_display.display())));
                    }
                };
                let file = File::from(file_fd);
                let metadata = file
                    .metadata()
                    .with_context(|| format!("could not inspect {}", root_display.display()))?;
                if !metadata.is_file() {
                    if mode == WalkMode::RejectSpecial {
                        bail!(
                            "build output {} contains unsupported non-regular entry",
                            root_display.display()
                        );
                    }
                    continue;
                }
                let segment = validate_segment(os_name, root_display)?;
                let mut file_segments = segments.clone();
                file_segments.push(segment);
                let size = metadata.len();
                collector.push(
                    file_segments,
                    size,
                    FileIdentity {
                        dev: metadata.dev(),
                        ino: metadata.ino(),
                        size,
                    },
                )?;
            }
            _ => {
                if mode == WalkMode::RejectSpecial {
                    bail!(
                        "build output {} contains unsupported non-regular entry",
                        root_display.display()
                    );
                }
                continue;
            }
        }
    }
    Ok(())
}
