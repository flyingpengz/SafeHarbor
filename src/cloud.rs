//! Files kept by OneDrive (and other cloud services) that Windows can't open: on a rescue disk
//! the Windows driver that opens them isn't there, and every one of them fails with error 1920.
//!
//! The ones that were downloaded still have all their contents on the drive and are read directly.
//! The online-only ones have nothing on the drive: read directly they'd be all zeros, so they're
//! refused instead of being saved as a file that looks fine and isn't.

use std::fs::File;
use std::io;
use std::path::Path;

/// "The file cannot be accessed by the system."
pub const ERROR_CANT_ACCESS_FILE: i32 = 1920;

/// The file's contents (or part of them) are only online.
#[derive(Debug)]
pub struct OnlineOnly;

impl std::fmt::Display for OnlineOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file is only online, its contents are not on this drive")
    }
}

impl std::error::Error for OnlineOnly {}

pub fn is_online_only(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<OnlineOnly>())
}

/// Windows can't open this file the usual way, as happens to cloud files on a rescue disk.
pub fn is_blocked(path: &Path) -> bool {
    matches!(File::open(path), Err(e) if e.raw_os_error() == Some(ERROR_CANT_ACCESS_FILE))
}

/// Open a file for reading, also when it's a downloaded cloud file Windows can't open itself.
pub fn open(path: &Path) -> io::Result<File> {
    match File::open(path) {
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(ERROR_CANT_ACCESS_FILE) => open_directly(path, e),
        other => other,
    }
}

/// The ranges (offset, length), in order, hold all of the file's bytes.
#[cfg(any(windows, test))]
fn covers(ranges: &[(i64, i64)], size: i64) -> bool {
    let mut end = 0;
    for &(offset, length) in ranges {
        if offset > end {
            return false;
        }
        end = end.max(offset + length);
    }
    end >= size
}

/// Open the data stored on the drive itself, past the cloud marker. `original` is the error to
/// give back when the file is blocked by something else.
#[cfg(windows)]
fn open_directly(path: &Path, original: io::Error) -> io::Result<File> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_TAG_INFO,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };
    // IO_REPARSE_TAG_CLOUD, _CLOUD_1 ... _CLOUD_F: they differ only in these four bits.
    const CLOUD_TAG: u32 = 0x9000_001A;
    const CLOUD_TAG_VARIANT: u32 = 0x0000_F000;

    let file = std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO { FileAttributes: 0, ReparseTag: 0 };
    let got = unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileAttributeTagInfo, (&raw mut info).cast(), size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32) };
    if got == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.ReparseTag & !CLOUD_TAG_VARIANT != CLOUD_TAG {
        return Err(original);
    }
    let online = FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    let size = file.metadata()?.len() as i64;
    // The attributes can be missing, so what's really stored has the last word.
    if info.FileAttributes & online != 0 || !covers(&stored_ranges(&file, size)?, size) {
        return Err(io::Error::other(OnlineOnly));
    }
    Ok(file)
}

/// The parts of the file that take up room on the drive. The rest would read as zeros.
#[cfg(windows)]
fn stored_ranges(file: &File, size: i64) -> io::Result<Vec<(i64, i64)>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::System::Ioctl::{FILE_ALLOCATED_RANGE_BUFFER, FSCTL_QUERY_ALLOCATED_RANGES};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let entry = size_of::<FILE_ALLOCATED_RANGE_BUFFER>();
    let mut found = Vec::new();
    let mut from = 0;
    while from < size {
        let query = FILE_ALLOCATED_RANGE_BUFFER { FileOffset: from, Length: size - from };
        let mut out = [FILE_ALLOCATED_RANGE_BUFFER { FileOffset: 0, Length: 0 }; 64];
        let mut bytes = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_QUERY_ALLOCATED_RANGES,
                (&raw const query).cast(),
                entry as u32,
                out.as_mut_ptr().cast(),
                size_of_val(&out) as u32,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        let more = if ok == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(e);
            }
            true
        } else {
            false
        };
        let got = &out[..bytes as usize / entry];
        found.extend(got.iter().map(|r| (r.FileOffset, r.Length)));
        match got.last() {
            Some(last) if more => from = last.FileOffset + last.Length,
            _ => break,
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_parts_are_noticed() {
        assert!(covers(&[], 0));
        assert!(covers(&[(0, 4096)], 100));
        assert!(covers(&[(0, 4096), (4096, 4096)], 8000));
        assert!(!covers(&[], 1));
        assert!(!covers(&[(0, 4096)], 5000));
        assert!(!covers(&[(4096, 4096)], 8000));
        assert!(!covers(&[(0, 4096), (8192, 4096)], 12000));
    }

    #[test]
    fn ordinary_files_open_as_usual() {
        let path = std::env::temp_dir().join(format!("sh_cloud_{}", std::process::id()));
        std::fs::write(&path, "hi").unwrap();
        assert!(!is_blocked(&path));
        assert_eq!(io::read_to_string(open(&path).unwrap()).unwrap(), "hi");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(open(&path).unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
