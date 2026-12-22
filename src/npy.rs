//! NumPy `.npy` files: written as little-endian float32, read as float32 or float64.
//! Arrays are C-ordered (last index fastest).

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

pub fn write(path: &Path, shape: &[usize], data: &[f32]) -> Result<()> {
    let header = header(shape, data.len())?;
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut w = BufWriter::new(file);
    w.write_all(&header)?;
    for chunk in data.chunks(1 << 14) {
        let bytes: Vec<u8> = chunk.iter().flat_map(|v| v.to_le_bytes()).collect();
        w.write_all(&bytes)?;
    }
    w.flush()?;
    Ok(())
}

/// The bytes of an `.npy` file, for sending rather than writing.
pub fn to_bytes(shape: &[usize], data: &[f32]) -> Result<Vec<u8>> {
    let mut bytes = header(shape, data.len())?;
    bytes.reserve(4 * data.len());
    bytes.extend(data.iter().flat_map(|v| v.to_le_bytes()));
    Ok(bytes)
}

/// Magic, version, header length and the header dictionary, padded so the data starts on a
/// 64-byte boundary.
fn header(shape: &[usize], len: usize) -> Result<Vec<u8>> {
    ensure!(
        shape.iter().product::<usize>() == len,
        "shape {shape:?} doesn't fit {len} values"
    );
    Ok(header_for(shape))
}

/// Bytes of the `.npy` file [`write`] writes for an array of `shape`: its header and four
/// bytes a value. Counted in 64 bits, so a 32-bit build (WebAssembly) can plan files larger
/// than it could hold.
pub fn file_len(shape: &[usize]) -> u64 {
    header_for(shape).len() as u64 + 4 * shape.iter().map(|&n| n as u64).product::<u64>()
}

/// [`header`] for any shape.
fn header_for(shape: &[usize]) -> Vec<u8> {
    let dims: Vec<String> = shape.iter().map(usize::to_string).collect();
    let shape = if dims.len() == 1 {
        format!("({},)", dims[0])
    } else {
        format!("({})", dims.join(", "))
    };
    let mut dict = format!("{{'descr': '<f4', 'fortran_order': False, 'shape': {shape}, }}");
    let used = 10 + dict.len() + 1;
    dict.push_str(&" ".repeat((64 - used % 64) % 64));
    dict.push('\n');
    let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
    bytes.extend((dict.len() as u16).to_le_bytes());
    bytes.extend(dict.as_bytes());
    bytes
}

/// Reads an array of float32 or float64 values, as float32.
pub fn read(path: &Path) -> Result<(Vec<usize>, Vec<f32>)> {
    parse(&fs::read(path)?)
}

/// An array of float32 or float64 values held in memory, as float32: its shape and values.
pub fn parse(bytes: &[u8]) -> Result<(Vec<usize>, Vec<f32>)> {
    let h = parse_header(bytes)?;
    holds_all(&h, (bytes.len() - h.data_start) as u64)?;
    Ok((h.shape, decode(&bytes[h.data_start..], h.wide)))
}

/// The shape of the array held in memory, its values not decoded: an error where [`parse`]
/// would give one.
pub fn shape_in(bytes: &[u8]) -> Result<Vec<usize>> {
    let h = parse_header(bytes)?;
    holds_all(&h, (bytes.len() - h.data_start) as u64)?;
    Ok(h.shape)
}

/// The shape of the array in the file at `path`, from its header and its length, its values
/// not read: an error where [`read`] would give one.
pub fn shape_of(path: &Path) -> Result<Vec<usize>> {
    Ok(stream(path)?.shape)
}

/// Whether `data` bytes after the header are exactly the values it announces.
fn holds_all(h: &Header, data: u64) -> Result<()> {
    let count: u64 = h.shape.iter().map(|&n| n as u64).product();
    let width = if h.wide { 8 } else { 4 };
    ensure!(
        data == width * count,
        "expected {count} float{} values",
        8 * width
    );
    Ok(())
}

/// An array read a piece at a time, as float32: for scanning files too large to hold (or, in
/// memory, [`stream_in`], too large to decode whole).
pub struct Stream<R = BufReader<File>> {
    pub shape: Vec<usize>,
    reader: R,
    wide: bool,
    left: usize,
}

/// Opens the array in the file at `path` for reading in pieces: an error where [`read`] would
/// give one, so a file planned from its pieces is one a run reads whole.
pub fn stream(path: &Path) -> Result<Stream> {
    let file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut prefix = vec![0u8; 10];
    reader.read_exact(&mut prefix).context("not an .npy file")?;
    ensure!(prefix.starts_with(b"\x93NUMPY"), "not an .npy file");
    let len = match prefix[6] {
        1 => u16::from_le_bytes([prefix[8], prefix[9]]) as usize,
        2 | 3 => {
            let mut more = [0u8; 2];
            reader.read_exact(&mut more).context("truncated header")?;
            prefix.extend(more);
            u32::from_le_bytes(prefix[8..12].try_into()?) as usize
        }
        v => bail!("unsupported .npy version {v}"),
    };
    let start = prefix.len();
    // A header is no longer than its file. Refused before room is made for it: a version 2
    // header may claim 4 GiB, which a file of twelve bytes would otherwise have zeroed.
    ensure!(start as u64 + len as u64 <= file_len, "truncated header");
    prefix.resize(start + len, 0);
    reader
        .read_exact(&mut prefix[start..])
        .context("truncated header")?;
    let h = parse_header(&prefix)?;
    holds_all(&h, file_len.saturating_sub(h.data_start as u64))?;
    let left = h.shape.iter().product();
    Ok(Stream {
        shape: h.shape,
        reader,
        wide: h.wide,
        left,
    })
}

/// An array held in memory read a piece at a time, decoding no more than a piece: an error
/// where [`parse`] would give one.
pub fn stream_in(bytes: &[u8]) -> Result<Stream<&[u8]>> {
    let h = parse_header(bytes)?;
    holds_all(&h, (bytes.len() - h.data_start) as u64)?;
    let left = h.shape.iter().product();
    Ok(Stream {
        shape: h.shape,
        reader: &bytes[h.data_start..],
        wide: h.wide,
        left,
    })
}

impl<R: Read> Stream<R> {
    /// The next `max` values or fewer, into `out`; false once there are none left.
    pub fn next_chunk(&mut self, out: &mut Vec<f32>, max: usize) -> Result<bool> {
        out.clear();
        let n = max.min(self.left);
        if n == 0 {
            return Ok(false);
        }
        let mut bytes = vec![0u8; n * if self.wide { 8 } else { 4 }];
        self.reader
            .read_exact(&mut bytes)
            .context("the file ends before its data does")?;
        out.extend(decode(&bytes, self.wide));
        self.left -= n;
        Ok(true)
    }
}

/// An array's shape and element type, and where its data starts.
struct Header {
    shape: Vec<usize>,
    /// float64 rather than float32.
    wide: bool,
    data_start: usize,
}

/// Parses the header at the start of `bytes`, which must hold all of it.
fn parse_header(bytes: &[u8]) -> Result<Header> {
    ensure!(
        bytes.len() >= 10 && bytes.starts_with(b"\x93NUMPY"),
        "not an .npy file"
    );
    let (len, start) = match bytes[6] {
        1 => (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10),
        2 | 3 => {
            ensure!(bytes.len() >= 12, "truncated header");
            (u32::from_le_bytes(bytes[8..12].try_into()?) as usize, 12)
        }
        v => bail!("unsupported .npy version {v}"),
    };
    // Not `start + len`, which wraps round where a `usize` is 32 bits (the browser's).
    ensure!(len <= bytes.len() - start, "truncated header");
    let header = std::str::from_utf8(&bytes[start..start + len])?;
    let wide = match quoted(after(header, "descr")?)? {
        "<f4" => false,
        "<f8" => true,
        other => bail!("unsupported dtype {other}; use little-endian float32 or float64"),
    };
    ensure!(
        after(header, "fortran_order")?.starts_with("False"),
        "Fortran-ordered arrays aren't supported; save with numpy.ascontiguousarray"
    );
    let shape_text = after(header, "shape")?;
    let close = shape_text.find(')').context("malformed shape")?;
    let shape: Vec<usize> = shape_text[1..close]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .context("malformed shape")?;
    Ok(Header {
        shape,
        wide,
        data_start: start + len,
    })
}

/// Little-endian float32 or float64 values, as float32.
fn decode(data: &[u8], wide: bool) -> Vec<f32> {
    if wide {
        data.as_chunks::<8>()
            .0
            .iter()
            .map(|&b| f64::from_le_bytes(b) as f32)
            .collect()
    } else {
        data.as_chunks::<4>()
            .0
            .iter()
            .map(|&b| f32::from_le_bytes(b))
            .collect()
    }
}

/// The text after `'key':` in a header dictionary.
fn after<'a>(header: &'a str, key: &str) -> Result<&'a str> {
    let tag = format!("'{key}':");
    let at = header
        .find(&tag)
        .with_context(|| format!("no {key} in the header"))?;
    Ok(header[at + tag.len()..].trim_start())
}

/// The contents of a leading single-quoted string.
fn quoted(text: &str) -> Result<&str> {
    let rest = text
        .strip_prefix('\'')
        .context("expected a quoted string")?;
    let end = rest.find('\'').context("unterminated string")?;
    Ok(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-npy-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for shape in [vec![7], vec![2, 3], vec![2, 3, 4]] {
            let data: Vec<f32> = (0..shape.iter().product::<usize>())
                .map(|v| v as f32 * 0.5)
                .collect();
            let path = dir.join("a.npy");
            write(&path, &shape, &data).unwrap();
            let bytes = fs::read(&path).unwrap();
            let header_len = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
            assert_eq!((10 + header_len) % 64, 0);
            assert_eq!(to_bytes(&shape, &data).unwrap(), bytes);
            assert_eq!(file_len(&shape), bytes.len() as u64);
            assert_eq!(read(&path).unwrap(), (shape.clone(), data.clone()));
            // In pieces, the same values.
            let mut s = stream(&path).unwrap();
            assert_eq!(s.shape, shape);
            let (mut all, mut chunk) = (Vec::new(), Vec::new());
            while s.next_chunk(&mut chunk, 5).unwrap() {
                all.extend_from_slice(&chunk);
            }
            assert_eq!(all, data);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// A file with bytes after its values, or too few, is refused however it is read: whole,
    /// for its shape, or a piece at a time, on disk or in memory. So a plan, which streams,
    /// passes no file that a run, which reads it whole, refuses.
    #[test]
    fn refuses_a_file_longer_or_shorter_than_its_values() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-npy-len-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let good = to_bytes(&[2, 3], &[1.0; 6]).unwrap();
        let long = [&good[..], &[0u8; 4]].concat();
        let short = &good[..good.len() - 4];
        let path = dir.join("a.npy");
        for (bytes, fine) in [(&good[..], true), (&long[..], false), (short, false)] {
            fs::write(&path, bytes).unwrap();
            let read_whole = read(&path).map(|_| ());
            let shape_on_disk = shape_of(&path).map(|_| ());
            let streamed = stream(&path).map(|_| ());
            let parsed = parse(bytes).map(|_| ());
            let shape_in_memory = shape_in(bytes).map(|_| ());
            let streamed_in_memory = stream_in(bytes).map(|_| ());
            for (way, answer) in [
                ("read", read_whole),
                ("shape_of", shape_on_disk),
                ("stream", streamed),
                ("parse", parsed),
                ("shape_in", shape_in_memory),
                ("stream_in", streamed_in_memory),
            ] {
                match answer {
                    Ok(()) => assert!(fine, "{way} took {} bytes", bytes.len()),
                    Err(e) => {
                        assert!(!fine, "{way}: {e:#}");
                        assert!(
                            format!("{e:#}").contains("expected 6 float32 values"),
                            "{e:#}"
                        );
                    }
                }
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// The most memory this process has held at once, in bytes, where the system says.
    fn peak_memory() -> Option<u64> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib * 1024)
    }

    /// A header that claims to be longer than its file is refused however the file is read,
    /// and on disk before room is made for it: a version 2 header says its length in four
    /// bytes, and twelve bytes that claimed 4 GiB had a plan, or a run server setting a run
    /// up, zero as much before it said the header was cut short.
    #[test]
    fn refuses_a_header_longer_than_its_file() {
        let dir =
            std::env::temp_dir().join(format!("vibe-rations-npy-header-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.npy");
        let claiming = |version: u8, len: u32, held: usize| {
            let mut bytes = b"\x93NUMPY".to_vec();
            bytes.extend([version, 0]);
            match version {
                1 => bytes.extend((len as u16).to_le_bytes()),
                _ => bytes.extend(len.to_le_bytes()),
            }
            bytes.extend(std::iter::repeat_n(b' ', held));
            bytes
        };
        for bytes in [
            claiming(1, 500, 0),
            claiming(2, 64, 63),
            claiming(2, 1 << 31, 100),
            claiming(3, u32::MAX, 0),
        ] {
            fs::write(&path, &bytes).unwrap();
            let before = peak_memory();
            for (way, answer) in [
                ("read", read(&path).map(|_| ())),
                ("shape_of", shape_of(&path).map(|_| ())),
                ("stream", stream(&path).map(|_| ())),
                ("parse", parse(&bytes).map(|_| ())),
                ("shape_in", shape_in(&bytes).map(|_| ())),
                ("stream_in", stream_in(&bytes).map(|_| ())),
            ] {
                let e = answer.expect_err(way);
                assert!(
                    format!("{e:#}").contains("truncated header"),
                    "{way}: {e:#}"
                );
            }
            if let (Some(before), Some(after)) = (before, peak_memory()) {
                assert!(
                    after - before < 1 << 30,
                    "{} MiB held for a file of {} bytes",
                    (after - before) >> 20,
                    bytes.len()
                );
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_float64() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-npy64-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let header = "{'descr': '<f8', 'fortran_order': False, 'shape': (2,), }";
        let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
        bytes.extend((header.len() as u16).to_le_bytes());
        bytes.extend(header.as_bytes());
        bytes.extend(1.5f64.to_le_bytes());
        bytes.extend((-2.0f64).to_le_bytes());
        let path = dir.join("b.npy");
        fs::write(&path, bytes).unwrap();
        assert_eq!(read(&path).unwrap(), (vec![2], vec![1.5, -2.0]));
        let mut chunk = Vec::new();
        assert!(stream(&path).unwrap().next_chunk(&mut chunk, 10).unwrap());
        assert_eq!(chunk, vec![1.5, -2.0]);
        fs::remove_dir_all(dir).unwrap();
    }
}
