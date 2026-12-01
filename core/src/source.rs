use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use flate2::read::MultiGzDecoder;

const BOM: &[u8] = b"\xEF\xBB\xBF";

pub(crate) struct ChunkReader {
    r: Box<dyn Read + Send>,
    carry: Vec<u8>,
    chunk: usize,
    first: bool,
    done: bool,
}

/// Open a `.dat` or gzip file (detected by magic bytes) as line-aligned chunks.
pub(crate) fn open_chunks(path: &Path, chunk_bytes: usize) -> io::Result<ChunkReader> {
    let mut br = BufReader::new(File::open(path)?);
    let gz = br.fill_buf()?.starts_with(&[0x1f, 0x8b]);
    let r: Box<dyn Read + Send> = if gz { Box::new(MultiGzDecoder::new(br)) } else { Box::new(br) };
    Ok(ChunkReader { r, carry: Vec::new(), chunk: chunk_bytes.max(1), first: true, done: false })
}

impl ChunkReader {
    fn fill(&mut self, buf: &mut Vec<u8>, n: usize) -> io::Result<bool> {
        let got = (&mut self.r).take(n as u64).read_to_end(buf)?;
        Ok(got < n) // true at EOF
    }

    fn next_chunk(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut buf = std::mem::take(&mut self.carry);
        loop {
            let want = if self.first { self.chunk.max(BOM.len()) } else { self.chunk };
            let eof = self.fill(&mut buf, want)?;
            if self.first {
                self.first = false;
                if buf.starts_with(BOM) {
                    buf.drain(..BOM.len());
                }
            }
            if eof {
                self.done = true;
                return Ok((!buf.is_empty()).then_some(buf));
            }
            if let Some(i) = memchr::memrchr(b'\n', &buf) {
                self.carry = buf.split_off(i + 1);
                return Ok(Some(buf));
            }
        }
    }
}

impl Iterator for ChunkReader {
    type Item = io::Result<Vec<u8>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.next_chunk() {
            Ok(c) => c.map(Ok),
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use std::io::Write;

    fn tmp(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(bytes).unwrap();
        f
    }
    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }
    fn collect(path: &Path, n: usize) -> Vec<Vec<u8>> {
        open_chunks(path, n).unwrap().map(|c| c.unwrap()).collect()
    }
    fn lines() -> Vec<u8> {
        (0..1000).flat_map(|i| format!("line{i:04}\n").into_bytes()).collect()
    }

    #[test]
    fn chunks_end_on_newlines_and_rejoin_to_file() {
        let data = lines();
        let f = tmp(&data);
        let c = collect(f.path(), 100);
        assert!(c.len() > 1);
        assert!(c[..c.len() - 1].iter().all(|x| x.ends_with(b"\n")));
        assert_eq!(c.concat(), data);
    }

    #[test]
    fn gz_and_plain_give_same_chunks() {
        let data = lines();
        let f = tmp(&gz(&data));
        assert_eq!(collect(f.path(), 100).concat(), data);
    }

    #[test]
    fn multi_member_gz_reads_all_members() {
        let f = tmp(&[gz(b"a\n"), gz(b"b\n")].concat());
        assert_eq!(collect(f.path(), 100).concat(), b"a\nb\n");
    }

    #[test]
    fn utf8_bom_is_skipped() {
        let f = tmp(b"\xEF\xBB\xBFab\n");
        assert_eq!(collect(f.path(), 100).concat(), b"ab\n");
    }

    #[test]
    fn truncated_gz_is_an_error() {
        let g = gz(&lines());
        let f = tmp(&g[..g.len() / 2]);
        assert!(open_chunks(f.path(), 100).unwrap().any(|c| c.is_err()));
    }

    #[test]
    fn line_longer_than_chunk_is_kept_whole() {
        let long = [vec![b'x'; 499], b"\n".to_vec()].concat();
        let data = [b"a\n".to_vec(), long.clone(), b"b\n".to_vec()].concat();
        let f = tmp(&data);
        let c = collect(f.path(), 64);
        assert!(c.iter().any(|x| x.windows(long.len()).any(|w| w == &long[..])));
        assert_eq!(c.concat(), data);
    }

    #[test]
    fn final_line_without_newline_is_kept() {
        let f = tmp(b"a\nb");
        assert_eq!(collect(f.path(), 2).concat(), b"a\nb");
    }

    #[test]
    fn zero_chunk_bytes_still_progresses() {
        let f = tmp(b"a\nbb\nc");
        assert_eq!(collect(f.path(), 0).concat(), b"a\nbb\nc");
    }
}
