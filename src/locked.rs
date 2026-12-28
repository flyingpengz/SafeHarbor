//! Reads files that Windows won't open because another program has them locked. The registry files
//! of the Windows on a drive are like that while any other tool has them loaded, and some tools
//! leave them loaded until the PC is restarted.
//!
//! Windows still says where on the drive such a file is, so it's read from the drive itself. That
//! needs administrator rights.

use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};

pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// Open a file for reading, also when it's locked.
pub fn open(path: &Path) -> io::Result<Box<dyn ReadSeek>> {
    match File::open(path) {
        Ok(f) => Ok(Box::new(f)),
        #[cfg(windows)]
        Err(e) if e.kind() != io::ErrorKind::NotFound => match raw::RawFile::open(path) {
            Ok(f) => Ok(Box::new(f)),
            Err(_) => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// A copy of a registry file in the temp folder, deleted when dropped.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct TempCopy {
    dir: PathBuf,
    pub file: PathBuf,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl TempCopy {
    /// `name` keeps copies made at the same time apart.
    pub fn new(path: &Path, name: &str) -> io::Result<TempCopy> {
        let dir = crate::system::staging(name).map_err(io::Error::other)?;
        let copy = TempCopy { file: dir.join("hive"), dir };
        io::copy(&mut open(path)?, &mut File::create(&copy.file)?)?;
        // Changes Windows hadn't written into the file itself yet.
        for log in [".LOG1", ".LOG2"] {
            let beside = |p: &Path| PathBuf::from(format!("{}{log}", p.display()));
            if let Ok(mut from) = open(&beside(path)) {
                let _ = File::create(beside(&copy.file)).and_then(|mut to| io::copy(&mut from, &mut to));
            }
        }
        Ok(copy)
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Where in the volume the byte at `pos` is, and how many bytes follow it there. Each piece is
/// (first cluster in the file, cluster after its last, cluster on the volume).
#[cfg(any(windows, test))]
fn locate(pieces: &[(i64, i64, i64)], cluster: u64, pos: u64) -> Option<(u64, u64)> {
    let at = (pos / cluster) as i64;
    let &(first, end, volume) = pieces.iter().find(|(first, end, _)| (*first..*end).contains(&at))?;
    // Negative: that part of the file isn't stored on the drive.
    if volume < 0 {
        return None;
    }
    let inside = pos - first as u64 * cluster;
    Some((volume as u64 * cluster + inside, (end - first) as u64 * cluster - inside))
}

#[cfg(windows)]
mod raw {
    use super::locate;
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Seek, SeekFrom};
    use std::os::windows::{fs::MetadataExt, fs::OpenOptionsExt, io::AsRawHandle};
    use std::path::Path;
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceW, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_ENCRYPTED, FILE_READ_ATTRIBUTES};
    use windows_sys::Win32::System::Ioctl::FSCTL_GET_RETRIEVAL_POINTERS;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    /// Volumes are read in whole blocks of this size, a multiple of every drive's sector size.
    const BLOCK: u64 = 64 * 1024;

    pub struct RawFile {
        volume: File,
        pieces: Vec<(i64, i64, i64)>,
        cluster: u64,
        size: u64,
        pos: u64,
        /// The last block read, and where on the volume it starts.
        block: Vec<u8>,
        block_at: Option<u64>,
    }

    impl RawFile {
        pub fn open(path: &Path) -> io::Result<RawFile> {
            let text = path.to_string_lossy();
            let drive = text.get(..3).filter(|d| d.ends_with(":\\")).ok_or_else(|| io::Error::other("not on a drive with a letter"))?;
            // Asking only about the file is allowed while it's locked.
            let file = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).open(path)?;
            let meta = file.metadata()?;
            if meta.file_attributes() & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_ENCRYPTED) != 0 {
                return Err(io::Error::other("the file is compressed or encrypted"));
            }
            let root: Vec<u16> = drive.encode_utf16().chain([0]).collect();
            let (mut sectors, mut bytes, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
            if unsafe { GetDiskFreeSpaceW(root.as_ptr(), &mut sectors, &mut bytes, &mut free, &mut total) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(RawFile {
                pieces: pieces(&file)?,
                volume: File::open(format!(r"\\.\{}", &drive[..2]))?,
                cluster: sectors as u64 * bytes as u64,
                size: meta.len(),
                pos: 0,
                block: Vec::new(),
                block_at: None,
            })
        }
    }

    /// Where the file's parts are on the volume.
    fn pieces(file: &File) -> io::Result<Vec<(i64, i64, i64)>> {
        let mut found = Vec::new();
        let mut from = 0i64;
        loop {
            // A count and the first cluster, then (cluster after this piece, cluster on the volume).
            let mut out = [0i64; 512];
            let mut bytes = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    file.as_raw_handle(),
                    FSCTL_GET_RETRIEVAL_POINTERS,
                    (&raw const from).cast(),
                    size_of::<i64>() as u32,
                    out.as_mut_ptr().cast(),
                    size_of_val(&out) as u32,
                    &mut bytes,
                    std::ptr::null_mut(),
                )
            };
            let error = io::Error::last_os_error();
            if ok == 0 && error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(error);
            }
            let count = (out[0] as u32 as usize).min((out.len() - 2) / 2);
            let mut first = out[1];
            for p in out[2..2 + count * 2].chunks_exact(2) {
                found.push((first, p[0], p[1]));
                first = p[0];
            }
            if ok != 0 || count == 0 {
                return Ok(found);
            }
            from = first;
        }
    }

    impl Read for RawFile {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.size || buf.is_empty() {
                return Ok(0);
            }
            let (at, together) = locate(&self.pieces, self.cluster, self.pos).ok_or_else(|| io::Error::other("part of the file isn't on the drive"))?;
            let start = at / BLOCK * BLOCK;
            if self.block_at != Some(start) {
                self.block_at = None;
                self.block.resize(BLOCK as usize, 0);
                self.volume.seek(SeekFrom::Start(start))?;
                // The volume's last block can be shorter.
                let mut got = 0;
                while got < self.block.len() {
                    match self.volume.read(&mut self.block[got..])? {
                        0 => break,
                        n => got += n,
                    }
                }
                self.block.truncate(got);
                self.block_at = Some(start);
            }
            let ready = self.block.get((at - start) as usize..).unwrap_or(&[]);
            let n = (buf.len() as u64).min(ready.len() as u64).min(together).min(self.size - self.pos) as usize;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf[..n].copy_from_slice(&ready[..n]);
            self.pos += n as u64;
            Ok(n)
        }
    }

    impl Seek for RawFile {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let at = match to {
                SeekFrom::Start(n) => Some(n),
                SeekFrom::Current(n) => self.pos.checked_add_signed(n),
                SeekFrom::End(n) => self.size.checked_add_signed(n),
            };
            self.pos = at.ok_or(io::ErrorKind::InvalidInput)?;
            Ok(self.pos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bytes_on_the_volume() {
        let pieces = [(0, 2, 100), (2, 5, 50), (5, 6, -1)];
        assert_eq!(locate(&pieces, 4096, 0), Some((409_600, 8192)));
        assert_eq!(locate(&pieces, 4096, 5000), Some((409_600 + 5000, 3192)));
        assert_eq!(locate(&pieces, 4096, 8192), Some((204_800, 12_288)));
        assert_eq!(locate(&pieces, 4096, 5 * 4096), None);
        assert_eq!(locate(&pieces, 4096, 6 * 4096), None);
    }

    /// Needs administrator rights, which GitHub's Windows machines have.
    #[cfg(windows)]
    #[test]
    fn reads_a_locked_file() {
        use std::os::windows::fs::OpenOptionsExt;
        if !crate::system::is_admin() {
            return;
        }
        let path = std::env::temp_dir().join(format!("sh_locked_{}", std::process::id()));
        let data: Vec<u8> = (0..300_001u32).map(|i| (i * 7 / 3) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&path).unwrap();
        lock.sync_all().unwrap();
        assert!(File::open(&path).is_err());
        let mut f = open(&path).unwrap();
        let mut got = Vec::new();
        f.read_to_end(&mut got).unwrap();
        assert!(got == data);
        f.seek(io::SeekFrom::Start(70_000)).unwrap();
        let mut some = [0u8; 9];
        f.read_exact(&mut some).unwrap();
        assert_eq!(some, data[70_000..70_009]);
        drop(lock);
        std::fs::remove_file(&path).unwrap();
    }
}
