//! Receives files uploaded by a paired phone.
//!
//! A file lands in [`Config::receive_dir`](crate::config::Config::receive_dir)
//! (`Downloads\PC Remote` by default) under the name the phone sent, with a
//! numeric suffix when that name is taken. The session writes one file at a
//! time; an upload that never reaches `file_end` is deleted, so the folder
//! never holds half a photo.

use protocol::MAX_FILE_NAME_LEN;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// A file being received.
pub struct IncomingFile {
    name: String,
    path: PathBuf,
    /// `None` once [`IncomingFile::finish`] took the handle.
    file: Option<File>,
    declared: u64,
    written: u64,
}

/// Why an upload failed.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("cannot write the file: {0}")]
    Io(#[from] io::Error),
    #[error("the file is larger than the declared size")]
    TooLarge,
    #[error("the upload ended after {written} of {declared} bytes")]
    Incomplete { written: u64, declared: u64 },
}

impl IncomingFile {
    /// Creates the target file. The name is reduced to one safe component, so
    /// a phone cannot write outside the receive directory.
    pub fn create(dir: &Path, name: &str, size: u64) -> Result<Self, FileError> {
        fs::create_dir_all(dir)?;
        let sanitized = sanitize(name);
        let path = unique_path(dir, &sanitized);
        // The reply must name the file that was actually created, suffix and all.
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&sanitized)
            .to_owned();
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            name,
            path,
            file: Some(file),
            declared: size,
            written: 0,
        })
    }

    /// Final name, with any ` (1)` suffix the folder required.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one chunk and stops at the declared size.
    pub fn write_chunk(&mut self, data: &[u8]) -> Result<(), FileError> {
        if self.written + data.len() as u64 > self.declared {
            return Err(FileError::TooLarge);
        }
        let file = self.file.as_mut().expect("file is open until finish");
        file.write_all(data)?;
        self.written += data.len() as u64;
        Ok(())
    }

    /// Flushes the file and returns its final name and path.
    pub fn finish(mut self) -> Result<(String, PathBuf), FileError> {
        if self.written != self.declared {
            return Err(FileError::Incomplete {
                written: self.written,
                declared: self.declared,
            });
        }
        let mut file = self.file.take().expect("file is open until finish");
        file.flush()?;
        Ok((self.name.clone(), self.path.clone()))
    }
}

impl Drop for IncomingFile {
    /// A dropped upload is incomplete, so its file is removed. `finish` takes
    /// the handle first, and the saved file is therefore kept.
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A file the PC sends to a phone.
pub struct OutgoingFile {
    name: String,
    size: u64,
    file: File,
}

impl OutgoingFile {
    /// Opens a file the user picked and reads the name and size a phone needs.
    /// A name the protocol rejects is cut to a safe one, so a long or odd file
    /// name does not block the transfer.
    pub fn open(path: &Path) -> Result<Self, FileError> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let raw = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
        Ok(Self {
            name: outbound_name(raw),
            size,
            file,
        })
    }

    /// Name the phone will save the file under.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Size of the file when it was opened, bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Reads the next chunk; 0 means the file ended.
    pub fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, FileError> {
        Ok(self.file.read(buf)?)
    }
}

/// Keeps a name the protocol accepts: no separators, no control characters,
/// no reserved Windows characters and at most [`MAX_FILE_NAME_LEN`] chars.
fn outbound_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .take(MAX_FILE_NAME_LEN)
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect();
    // A trailing dot or space is dropped by Windows and by the phone.
    let trimmed = out.trim_end_matches(['.', ' ']);
    if trimmed.len() != out.len() {
        out.truncate(trimmed.len());
    }
    if out.is_empty() {
        "file".to_owned()
    } else {
        out
    }
}

/// Keeps the last path component and replaces characters Windows reserves.
fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out = String::with_capacity(base.len());
    for c in base.chars().take(MAX_FILE_NAME_LEN) {
        if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    // Windows strips trailing dots and spaces, which would make the path in
    // the reply differ from the file on disk.
    let trimmed = out.trim().trim_end_matches('.').trim_end();
    if trimmed.is_empty() {
        "file".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Avoids overwriting an existing file by adding ` (1)`, ` (2)`, ...
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let extension = path.extension().and_then(|s| s.to_str());
    for n in 1..10_000 {
        let file = match extension {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dir.join(file);
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("pc-remote-files-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_and_finishes_a_file() {
        let dir = temp_dir();
        let mut file = IncomingFile::create(&dir, "notes.txt", 5).unwrap();
        file.write_chunk(b"he").unwrap();
        file.write_chunk(b"llo").unwrap();
        let (name, path) = file.finish().unwrap();
        assert_eq!(name, "notes.txt");
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn path_components_are_stripped() {
        let dir = temp_dir();
        let file = IncomingFile::create(&dir, "../../evil.txt", 0).unwrap();
        assert_eq!(file.name(), "evil.txt");
        assert_eq!(file.path(), dir.join("evil.txt"));
        drop(file);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn existing_names_get_a_suffix() {
        let dir = temp_dir();
        std::fs::write(dir.join("photo.jpg"), b"old").unwrap();
        let file = IncomingFile::create(&dir, "photo.jpg", 0).unwrap();
        assert_eq!(file.name(), "photo (1).jpg");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outgoing_file_reports_name_and_size() {
        let dir = temp_dir();
        let path = dir.join("report.pdf");
        std::fs::write(&path, b"hello world").unwrap();
        let mut file = OutgoingFile::open(&path).unwrap();
        assert_eq!(file.name(), "report.pdf");
        assert_eq!(file.size(), 11);
        let mut buf = [0u8; 5];
        assert_eq!(file.read_chunk(&mut buf).unwrap(), 5);
        assert_eq!(&buf, b"hello");
        assert_eq!(file.read_chunk(&mut buf[..1]).unwrap(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outgoing_names_are_made_safe() {
        assert_eq!(outbound_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(outbound_name("dir/file.txt"), "dir_file.txt");
        assert_eq!(outbound_name(".."), "file");
        assert_eq!(outbound_name(""), "file");
        assert_eq!(outbound_name(&"x".repeat(300)).len(), MAX_FILE_NAME_LEN);
    }

    #[test]
    fn unfinished_uploads_are_removed() {
        let dir = temp_dir();
        let path = {
            let mut file = IncomingFile::create(&dir, "partial.bin", 10).unwrap();
            file.write_chunk(b"abc").unwrap();
            file.path().to_path_buf()
        };
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn oversized_and_incomplete_uploads_fail() {
        let dir = temp_dir();
        let mut file = IncomingFile::create(&dir, "big.bin", 2).unwrap();
        file.write_chunk(b"abc").unwrap_err();
        drop(file);

        let mut short = IncomingFile::create(&dir, "short.bin", 4).unwrap();
        short.write_chunk(b"ab").unwrap();
        assert!(matches!(
            short.finish(),
            Err(FileError::Incomplete {
                written: 2,
                declared: 4
            })
        ));
        assert!(!dir.join("short.bin").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
