//! SEG-Y files with their headers: the binary file header, and each trace's header and
//! samples, where SEG Y rev 1 (Norris & Faichney 2002) puts them. Model sections come so
//! (crate::section), with headers that say nothing; field data come so too, an
//! ocean-bottom seismometer's receiver gather a file of traces, one a shot, whose headers say
//! where the shot and the receiver were and when recording began (crate::gathers).
//!
//! Big-endian, as the standard has it, or little-endian, as some writers make them: the
//! sample format code makes sense in one byte order only. Samples are IBM or IEEE floats or
//! two's complement integers of 1, 2 or 4 bytes. A trace's length is its own header's where
//! that gives one and the binary header doesn't fix them all, as revision 0 allowed.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

/// A SEG-Y file's traces, with what its binary header says of them.
#[derive(Debug, Clone)]
pub struct Segy {
    /// Microseconds between samples, as the binary header gives it (bytes 3217–3218); a
    /// trace's own header may give another.
    pub interval: u16,
    /// The sample format code (bytes 3225–3226).
    pub format: i16,
    /// Whether the file is little-endian, against the standard.
    pub little_endian: bool,
    pub traces: Vec<Trace>,
}

/// One trace: its header and its samples.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    pub header: TraceHeader,
    pub samples: Vec<f32>,
}

/// What this crate reads of a trace's 240-byte header, as stored: positions from 1, as the
/// standard numbers them. Coordinates, elevations and depths are scaled by
/// [`TraceHeader::coordinate`] and [`TraceHeader::elevation`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TraceHeader {
    /// Trace sequence number within the line (1–4) and within the file (5–8).
    pub line_sequence: i32,
    pub file_sequence: i32,
    /// The original field record number, FFID (9–12), and the trace's number within it
    /// (13–16).
    pub field_record: i32,
    pub channel: i32,
    /// The energy source point number (17–20).
    pub source_point: i32,
    /// The trace identification code (29–30): 1 seismic data, 2 dead.
    pub kind: i16,
    /// Distance from the source point to the receiver group (37–40), unscaled.
    pub offset: i32,
    /// The receiver group's elevation (41–44), negative below sea level.
    pub receiver_elevation: i32,
    /// The surface's elevation at the source (45–48) and the source's depth below it (49–52).
    pub surface_elevation: i32,
    pub source_depth: i32,
    /// Water depth at the source (61–64) and at the group (65–68).
    pub source_water_depth: i32,
    pub receiver_water_depth: i32,
    /// The scalars for elevations and depths (69–70) and for coordinates (71–72): positive
    /// multiplies, negative divides, 0 leaves as stored.
    pub elevation_scalar: i16,
    pub coordinate_scalar: i16,
    /// The source's x and y (73–80) and the receiver group's (81–88): easting and northing,
    /// or longitude and latitude.
    pub source_x: i32,
    pub source_y: i32,
    pub receiver_x: i32,
    pub receiver_y: i32,
    /// What coordinates are in (89–90): 1 length, 2 seconds of arc, 3 decimal degrees, 4
    /// degrees, minutes and seconds (DDDMMSS.ss); 0 unsaid.
    pub coordinate_units: i16,
    /// Milliseconds from the source's start to the first sample (109–110), negative if
    /// recording began first.
    pub delay: i16,
    /// The trace's samples (115–116) and microseconds between them (117–118); 0 for the
    /// binary header's.
    pub samples: u16,
    pub interval: u16,
}

/// Applies a SEG-Y scalar: positive multiplies, negative divides, 0 leaves `v` as stored.
pub fn scaled(v: i32, scalar: i16) -> f64 {
    match scalar {
        0 => v as f64,
        s if s > 0 => v as f64 * s as f64,
        s => v as f64 / -(s as f64),
    }
}

impl TraceHeader {
    /// A coordinate (`source_x` and the others) with its scalar applied.
    pub fn coordinate(&self, v: i32) -> f64 {
        scaled(v, self.coordinate_scalar)
    }

    /// An elevation or depth with its scalar applied.
    pub fn elevation(&self, v: i32) -> f64 {
        scaled(v, self.elevation_scalar)
    }

    pub fn is_dead(&self) -> bool {
        self.kind == 2
    }
}

/// The sample formats read, by code: their bytes, and what the code says.
fn sample_bytes(format: i16) -> Option<usize> {
    match format {
        1 | 2 | 5 => Some(4),
        3 => Some(2),
        8 => Some(1),
        _ => None,
    }
}

/// Reads a SEG-Y file; see [`parse`].
pub fn read(path: &Path) -> Result<Segy> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&bytes).with_context(|| format!("in {}", path.display()))
}

/// Parses a SEG-Y file held in memory, each trace as long as its own header says unless the
/// binary header fixes them all (bytes 3503–3504) or the trace's header says nothing.
pub fn parse(bytes: &[u8]) -> Result<Segy> {
    parse_as(bytes, false)
}

/// Parses a SEG-Y file whose traces all have the binary header's length, whatever their own
/// headers say: sections written with headers left blank or wrong.
pub fn parse_fixed(bytes: &[u8]) -> Result<Segy> {
    parse_as(bytes, true)
}

fn parse_as(bytes: &[u8], fixed: bool) -> Result<Segy> {
    ensure!(bytes.len() >= 3600, "too short for a SEG-Y file");
    let big = i16::from_be_bytes([bytes[3224], bytes[3225]]);
    let little = i16::from_le_bytes([bytes[3224], bytes[3225]]);
    let (format, little_endian) = match (sample_bytes(big), sample_bytes(little)) {
        (Some(_), _) => (big, false),
        (None, Some(_)) => (little, true),
        (None, None) => bail!(
            "sample format {big} isn't supported, only 1 (IBM float), 5 (IEEE float) and 2, 3 \
             and 8 (integers of 4, 2 and 1 bytes)"
        ),
    };
    let r = Reader {
        bytes,
        little_endian,
    };
    // Unsigned: some writers go past 32767 samples.
    let interval = r.u16(3216);
    let samples = r.u16(3220) as usize;
    let fixed = fixed || r.i16(3502) == 1;
    let extended = r.i16(3504);
    ensure!(
        extended >= 0,
        "a variable number of extended text headers isn't supported"
    );
    let width = sample_bytes(format).expect("checked above");
    let mut at = 3600 + 3200 * extended as usize;
    let mut traces = Vec::new();
    while at < bytes.len() {
        ensure!(
            bytes.len() - at >= 240,
            "{} bytes after trace {} are too few for a trace header",
            bytes.len() - at,
            traces.len()
        );
        let header = r.header(at);
        let n = if fixed || header.samples == 0 {
            samples
        } else {
            header.samples as usize
        };
        ensure!(
            n > 0,
            "trace {} has no samples: the binary header gives {samples} per trace",
            traces.len()
        );
        let end = at + 240 + width * n;
        ensure!(
            end <= bytes.len(),
            "trace {} of {n} samples runs {} bytes past the file's end",
            traces.len(),
            end - bytes.len()
        );
        let samples = r.samples(at + 240, n, format);
        traces.push(Trace { header, samples });
        at = end;
    }
    Ok(Segy {
        interval,
        format,
        little_endian,
        traces,
    })
}

/// Reads a Seismic Unix file (`.su`; crate::section reads one as a SEG-Y file).
pub fn read_su(path: &Path) -> Result<Segy> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    parse_su(&bytes).with_context(|| format!("in {}", path.display()))
}

/// Parses a Seismic Unix file held in memory: SEG-Y's trace headers each followed by its
/// samples as IEEE floats, with no file headers, all in the byte order of the machine that
/// wrote them. That order is the one in which every trace's length (bytes 115–116) walks the
/// file to its end; little-endian is tried first, as SU files are mostly written on x86. The
/// interval is the first trace's (bytes 117–118), whatever its unit.
pub fn parse_su(bytes: &[u8]) -> Result<Segy> {
    ensure!(bytes.len() >= 240, "too short for a Seismic Unix file");
    let walks = |little_endian: bool| {
        let r = Reader {
            bytes,
            little_endian,
        };
        let mut at = 0;
        while at < bytes.len() {
            if bytes.len() - at < 240 {
                return false;
            }
            let n = r.u16(at + 114) as usize;
            if n == 0 || bytes.len() - at - 240 < 4 * n {
                return false;
            }
            at += 240 + 4 * n;
        }
        true
    };
    let Some(little_endian) = [true, false].into_iter().find(|&l| walks(l)) else {
        bail!(
            "its trace lengths (bytes 115–116) don't walk it to its end in either byte order: \
             not a Seismic Unix file of floats"
        );
    };
    let r = Reader {
        bytes,
        little_endian,
    };
    let mut traces = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let header = r.header(at);
        let n = header.samples as usize;
        traces.push(Trace {
            header,
            samples: r.samples(at + 240, n, 5),
        });
        at += 240 + 4 * n;
    }
    Ok(Segy {
        interval: traces[0].header.interval,
        format: 5,
        little_endian,
        traces,
    })
}

/// Reads numbers in one byte order.
struct Reader<'a> {
    bytes: &'a [u8],
    little_endian: bool,
}

impl Reader<'_> {
    fn i16(&self, at: usize) -> i16 {
        let b = [self.bytes[at], self.bytes[at + 1]];
        if self.little_endian {
            i16::from_le_bytes(b)
        } else {
            i16::from_be_bytes(b)
        }
    }

    fn u16(&self, at: usize) -> u16 {
        self.i16(at) as u16
    }

    fn u32(&self, at: usize) -> u32 {
        let b = [
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ];
        if self.little_endian {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    }

    fn i32(&self, at: usize) -> i32 {
        self.u32(at) as i32
    }

    /// The trace header at `at`; offsets below are the standard's less one.
    fn header(&self, at: usize) -> TraceHeader {
        let i32_at = |p: usize| self.i32(at + p - 1);
        let i16_at = |p: usize| self.i16(at + p - 1);
        TraceHeader {
            line_sequence: i32_at(1),
            file_sequence: i32_at(5),
            field_record: i32_at(9),
            channel: i32_at(13),
            source_point: i32_at(17),
            kind: i16_at(29),
            offset: i32_at(37),
            receiver_elevation: i32_at(41),
            surface_elevation: i32_at(45),
            source_depth: i32_at(49),
            source_water_depth: i32_at(61),
            receiver_water_depth: i32_at(65),
            elevation_scalar: i16_at(69),
            coordinate_scalar: i16_at(71),
            source_x: i32_at(73),
            source_y: i32_at(77),
            receiver_x: i32_at(81),
            receiver_y: i32_at(85),
            coordinate_units: i16_at(89),
            delay: i16_at(109),
            samples: i16_at(115) as u16,
            interval: i16_at(117) as u16,
        }
    }

    fn samples(&self, at: usize, n: usize, format: i16) -> Vec<f32> {
        (0..n)
            .map(|k| match format {
                1 => ibm_to_f32(self.u32(at + 4 * k)),
                2 => self.i32(at + 4 * k) as f32,
                3 => self.i16(at + 2 * k) as f32,
                5 => f32::from_bits(self.u32(at + 4 * k)),
                8 => self.bytes[at + k] as i8 as f32,
                _ => unreachable!("formats are checked before the traces are read"),
            })
            .collect()
    }
}

/// An IBM System/360 single-precision float: a sign, an exponent of 16 biased by 64 and a
/// 24-bit fraction. SEG-Y's sample format 1.
pub fn ibm_to_f32(w: u32) -> f32 {
    let fraction = (w & 0x00ff_ffff) as f64 / (1u32 << 24) as f64;
    let exponent = ((w >> 24) & 0x7f) as i32 - 64;
    let v = fraction * 16f64.powi(exponent);
    (if w >> 31 == 1 { -v } else { v }) as f32
}

/// A SEG-Y file of `traces`, revision 1, big-endian, IEEE floats (format 5), every trace as
/// long as the first and `interval` microseconds between samples; each trace's header as
/// given, its length and interval filled in. The text header is blank. For tests, and for
/// synthetic gathers to read back as field data are.
pub fn to_bytes(interval: u16, traces: &[Trace]) -> Result<Vec<u8>> {
    let samples = traces.first().map_or(0, |t| t.samples.len());
    ensure!(
        traces.iter().all(|t| t.samples.len() == samples),
        "every trace must be as long as the first"
    );
    let n = u16::try_from(samples).context("more than 65535 samples a trace")?;
    let mut b = vec![b' '; 3200];
    b.resize(3600, 0);
    b[3216..3218].copy_from_slice(&interval.to_be_bytes());
    b[3220..3222].copy_from_slice(&n.to_be_bytes());
    b[3224..3226].copy_from_slice(&5i16.to_be_bytes());
    b[3500..3502].copy_from_slice(&0x0100u16.to_be_bytes());
    b[3502..3504].copy_from_slice(&1i16.to_be_bytes());
    for t in traces {
        let h = &t.header;
        let mut head = [0u8; 240];
        let mut put32 = |p: usize, v: i32| head[p - 1..p + 3].copy_from_slice(&v.to_be_bytes());
        for (p, v) in [
            (1, h.line_sequence),
            (5, h.file_sequence),
            (9, h.field_record),
            (13, h.channel),
            (17, h.source_point),
            (37, h.offset),
            (41, h.receiver_elevation),
            (45, h.surface_elevation),
            (49, h.source_depth),
            (61, h.source_water_depth),
            (65, h.receiver_water_depth),
            (73, h.source_x),
            (77, h.source_y),
            (81, h.receiver_x),
            (85, h.receiver_y),
        ] {
            put32(p, v);
        }
        let mut put16 = |p: usize, v: i16| head[p - 1..p + 1].copy_from_slice(&v.to_be_bytes());
        for (p, v) in [
            (29, h.kind),
            (69, h.elevation_scalar),
            (71, h.coordinate_scalar),
            (89, h.coordinate_units),
            (109, h.delay),
            (115, n as i16),
            (117, interval as i16),
        ] {
            put16(p, v);
        }
        b.extend_from_slice(&head);
        for v in &t.samples {
            b.extend_from_slice(&v.to_bits().to_be_bytes());
        }
    }
    Ok(b)
}

/// Writes [`to_bytes`] to `path`.
pub fn write(path: &Path, interval: u16, traces: &[Trace]) -> Result<()> {
    std::fs::write(path, to_bytes(interval, traces)?)
        .with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An IBM float for a value that has one (tests only: truncates the fraction).
    pub(crate) fn f32_to_ibm(v: f32) -> u32 {
        if v == 0.0 {
            return 0;
        }
        let sign = if v < 0.0 { 1u32 << 31 } else { 0 };
        let mut m = v.abs() as f64;
        let mut e = 64i32;
        while m >= 1.0 {
            m /= 16.0;
            e += 1;
        }
        while m < 1.0 / 16.0 {
            m *= 16.0;
            e -= 1;
        }
        sign | (e as u32) << 24 | (m * (1u32 << 24) as f64) as u32
    }

    fn header() -> TraceHeader {
        TraceHeader {
            line_sequence: 7,
            file_sequence: 3,
            field_record: 1234,
            channel: 2,
            source_point: 5678,
            kind: 1,
            offset: -2500,
            receiver_elevation: -40125,
            surface_elevation: 0,
            source_depth: 1000,
            source_water_depth: 3_900_000,
            receiver_water_depth: 4_012_500,
            elevation_scalar: -100,
            coordinate_scalar: -1000,
            source_x: 512_345_678,
            source_y: -137_000_001,
            receiver_x: 1,
            receiver_y: -1,
            coordinate_units: 2,
            delay: -250,
            samples: 0,
            interval: 0,
        }
    }

    /// Every header field and sample the writer puts down reads back as it was.
    #[test]
    fn reads_back_what_it_writes() {
        let traces: Vec<Trace> = (0..3)
            .map(|t| Trace {
                header: TraceHeader {
                    field_record: 100 + t,
                    ..header()
                },
                samples: (0..5).map(|s| t as f32 - 0.25 * s as f32).collect(),
            })
            .collect();
        let s = parse(&to_bytes(4000, &traces).unwrap()).unwrap();
        assert_eq!((s.interval, s.format, s.little_endian), (4000, 5, false));
        assert_eq!(s.traces.len(), 3);
        for (read, wrote) in s.traces.iter().zip(&traces) {
            let want = TraceHeader {
                samples: 5,
                interval: 4000,
                ..wrote.header
            };
            assert_eq!(read.header, want);
            assert_eq!(read.samples, wrote.samples);
        }
        let h = &s.traces[0].header;
        assert_eq!(h.coordinate(h.source_x), 512_345.678);
        assert_eq!(h.elevation(h.receiver_elevation), -401.25);
        assert_eq!(scaled(12, 100), 1200.0);
        assert_eq!(scaled(12, 0), 12.0);
    }

    /// Seismic Unix files: SEG-Y without its file headers, floats in either byte order.
    #[test]
    fn reads_seismic_unix_files() {
        let traces: Vec<Trace> = (0..4)
            .map(|t| Trace {
                header: TraceHeader {
                    line_sequence: t + 1,
                    ..header()
                },
                samples: (0..7).map(|s| t as f32 * 1000.0 + s as f32 * 0.5).collect(),
            })
            .collect();
        // Big-endian: a SEG-Y file's traces alone.
        let segy = to_bytes(25, &traces).unwrap();
        let big = parse_su(&segy[3600..]).unwrap();
        assert!(!big.little_endian);
        // Little-endian, as SU writes on x86: each trace's words reversed.
        let mut little = Vec::new();
        for t in &traces {
            let mut h = [0u8; 240];
            h[0..4].copy_from_slice(&t.header.line_sequence.to_le_bytes());
            h[114..116].copy_from_slice(&7u16.to_le_bytes());
            h[116..118].copy_from_slice(&25u16.to_le_bytes());
            little.extend_from_slice(&h);
            for v in &t.samples {
                little.extend_from_slice(&v.to_le_bytes());
            }
        }
        let small = parse_su(&little).unwrap();
        assert!(small.little_endian);
        for s in [&big, &small] {
            assert_eq!((s.interval, s.format, s.traces.len()), (25, 5, 4));
            for (read, wrote) in s.traces.iter().zip(&traces) {
                assert_eq!(read.samples, wrote.samples);
                assert_eq!(read.header.line_sequence, wrote.header.line_sequence);
            }
        }
        // A file cut short is no SU file in either order.
        assert!(parse_su(&little[..little.len() - 4]).is_err());
    }

    /// The sample formats as the standard defines them, big- and little-endian alike; and
    /// traces of different lengths, as revision 0 allowed, where the binary header doesn't
    /// fix the length.
    #[test]
    fn reads_every_format_in_either_byte_order() {
        let values = [1.5f32, -118.625, 0.0, 100.0, -3.0];
        for little in [false, true] {
            for (format, width) in [(1i16, 4usize), (2, 4), (3, 2), (5, 4), (8, 1)] {
                let mut b = vec![0u8; 3600];
                let put16 = |b: &mut Vec<u8>, at: usize, v: i16| {
                    let bytes = if little {
                        v.to_le_bytes()
                    } else {
                        v.to_be_bytes()
                    };
                    b[at..at + 2].copy_from_slice(&bytes);
                };
                put16(&mut b, 3216, 2000);
                put16(&mut b, 3220, 5);
                put16(&mut b, 3224, format);
                // Two traces: five samples (the binary header's), then three (its own).
                for (t, n) in [(0, 0i16), (1, 3)] {
                    let mut head = vec![0u8; 240];
                    put16(&mut head, 8, 200 + t);
                    put16(&mut head, 114, n);
                    b.extend_from_slice(&head);
                    let count = if n == 0 { 5 } else { n as usize };
                    for &v in &values[..count] {
                        let w: Vec<u8> = match format {
                            1 => word(f32_to_ibm(v), little),
                            2 => word(v as i32 as u32, little),
                            3 => {
                                let v = v as i16;
                                if little {
                                    v.to_le_bytes().to_vec()
                                } else {
                                    v.to_be_bytes().to_vec()
                                }
                            }
                            5 => word(v.to_bits(), little),
                            _ => vec![v as i8 as u8],
                        };
                        assert_eq!(w.len(), width);
                        b.extend_from_slice(&w);
                    }
                }
                let s = parse(&b).unwrap_or_else(|e| panic!("format {format}: {e:#}"));
                assert_eq!((s.format, s.little_endian), (format, little));
                assert_eq!(s.traces.len(), 2, "format {format}");
                assert_eq!(s.traces[1].samples.len(), 3);
                let exact = matches!(format, 1 | 5);
                for (got, &want) in s.traces[0].samples.iter().zip(&values) {
                    let want = if exact { want } else { want.trunc() };
                    assert_eq!(*got, want, "format {format}, little-endian {little}");
                }
                // FFID's low half, where a little-endian file keeps it.
                let ffid = s.traces[1].header.field_record;
                assert_eq!(if little { ffid } else { ffid >> 16 }, 201);
                // Fixed by the caller, both are five samples: eight values don't make two.
                assert!(parse_fixed(&b).is_err());
            }
        }
    }

    fn word(w: u32, little: bool) -> Vec<u8> {
        if little {
            w.to_le_bytes().to_vec()
        } else {
            w.to_be_bytes().to_vec()
        }
    }

    #[test]
    fn decodes_ibm_floats() {
        // The textbook example, and values near Marmousi2's.
        assert_eq!(ibm_to_f32(0xc276_a000), -118.625);
        assert_eq!(ibm_to_f32(0x4110_0000), 1.0);
        assert_eq!(ibm_to_f32(0x4264_0000), 100.0);
        assert_eq!(ibm_to_f32(0), 0.0);
        for v in [1.5f32, 2.802, 0.291_08, 1.01, 4700.0] {
            let back = ibm_to_f32(f32_to_ibm(v));
            assert!((back - v).abs() <= 1e-6 * v, "{v} came back as {back}");
        }
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(parse(&[0u8; 100]).is_err());
        let mut b = vec![0u8; 3600];
        b[3224..3226].copy_from_slice(&4i16.to_be_bytes());
        let e = parse(&b).unwrap_err().to_string();
        assert!(e.contains("format 4"), "{e}");
        let mut b = to_bytes(
            1000,
            &[Trace {
                header: header(),
                samples: vec![1.0; 4],
            }],
        )
        .unwrap();
        b.pop();
        let e = parse(&b).unwrap_err().to_string();
        assert!(e.contains("past the file's end"), "{e}");
    }
}
