//! File access behind a trait so transfer tests need no disk.

use std::io::{Read, Seek, SeekFrom};

use sha2::{Digest, Sha256};

pub trait FileReader: Send + Sync {
    fn size(&self, path: &str) -> std::io::Result<u64>;
    /// Reads up to `len` bytes starting at `offset` (fewer only at end of file).
    fn read_at(&self, path: &str, offset: u64, len: u64) -> std::io::Result<Vec<u8>>;
    /// Lowercase hex SHA-256 of the whole file (streamed).
    fn sha256(&self, path: &str) -> std::io::Result<String>;
}

pub struct FsReader;

impl FileReader for FsReader {
    fn size(&self, path: &str) -> std::io::Result<u64> {
        Ok(std::fs::metadata(path)?.len())
    }

    fn read_at(&self, path: &str, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::with_capacity(len as usize);
        f.take(len).read_to_end(&mut buf)?;
        Ok(buf)
    }

    fn sha256(&self, path: &str) -> std::io::Result<String> {
        let mut f = std::fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ranges_and_hashes_without_loading_everything() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.bin");
        std::fs::write(&p, b"hello world").unwrap();
        let path = p.to_str().unwrap();
        let r = FsReader;
        assert_eq!(r.size(path).unwrap(), 11);
        assert_eq!(r.read_at(path, 6, 5).unwrap(), b"world");
        assert_eq!(r.read_at(path, 6, 100).unwrap(), b"world", "short read at end of file");
        assert_eq!(r.sha256(path).unwrap(), "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9");
        assert!(r.size("definitely/missing").is_err());
    }
}
