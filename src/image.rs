//! Pictures of wavefield sections over the model, and of receiver gathers: as RGBA pixels
//! (for the web app) and as PNG files.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::{Context, Result};

/// Blue (negative) through white (zero) to red (positive), for v in [-1, 1].
fn diverging(v: f32) -> [f32; 3] {
    let t = if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) };
    if t >= 0.0 {
        [1.0, 1.0 - t, 1.0 - t]
    } else {
        [1.0 + t, 1.0 + t, 1.0]
    }
}

/// Dark violet through blue, teal and green to yellow (viridis's stops), for t in [0, 1]: a
/// sequential scale whose lightness rises steadily, for models.
fn sequential(t: f32) -> [f32; 3] {
    const STOPS: [[f32; 3]; 5] = [
        [0.267, 0.005, 0.329],
        [0.229, 0.322, 0.546],
        [0.128, 0.567, 0.551],
        [0.369, 0.789, 0.383],
        [0.993, 0.906, 0.144],
    ];
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) } * 4.0;
    let i = (t.floor() as usize).min(3);
    let f = t - i as f32;
    std::array::from_fn(|c| STOPS[i][c] * (1.0 - f) + STOPS[i + 1][c] * f)
}

fn rgba(colours: impl Iterator<Item = [f32; 3]>) -> Vec<u8> {
    let mut out = Vec::new();
    for c in colours {
        out.extend(c.map(|c| (c * 255.0).round() as u8));
        out.push(255);
    }
    out
}

/// Values from `lo` (dark) to `hi` (light), RGBA; beyond them the ends' colours.
pub fn sequential_rgba(values: &[f32], lo: f32, hi: f32) -> Vec<u8> {
    let span = if hi > lo { hi - lo } else { 1.0 };
    rgba(values.iter().map(|&v| sequential((v - lo) / span)))
}

/// Signed values, RGBA: blue (negative) through white to red (positive), linear in value /
/// `clip`, so that two pictures with the same clip compare.
pub fn signed_rgba(values: &[f32], clip: f32) -> Vec<u8> {
    let clip = if clip > 0.0 { clip } else { 1.0 };
    rgba(values.iter().map(|&v| diverging(v / clip)))
}

/// A 2D slice of a wavefield, row-major with the top row first.
pub struct Section<'a> {
    pub width: usize,
    pub height: usize,
    pub values: &'a [f32],
    /// The value drawn at full colour; larger magnitudes saturate.
    pub clip: f32,
    /// Brightness per value, 1 for white; darker shades show the model under the wavefield.
    pub shade: &'a [f32],
}

/// A section's colours at one pixel per value, RGBA. The colour follows the signed square root
/// of value / clip, so weak arrivals show next to strong ones.
pub fn section_rgba(s: &Section) -> Vec<u8> {
    let clip = if s.clip > 0.0 { s.clip } else { 1.0 };
    let mut rgba = Vec::with_capacity(s.values.len() * 4);
    for (&v, &shade) in s.values.iter().zip(s.shade) {
        let v = v / clip;
        let c = diverging(v.signum() * v.abs().sqrt());
        rgba.extend(c.map(|c| (c * shade * 255.0).round() as u8));
        rgba.push(255);
    }
    rgba
}

/// How a signed picture's colour follows its values, from -clip to +clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// With the signed square root of value / clip ([`section_rgba`]): wavefield sections.
    Sqrt,
    /// In proportion to value / clip ([`signed_rgba`]): an inversion's updates and gradient.
    Linear,
}

impl Scale {
    /// The scale called `name`: sqrt or linear.
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "sqrt" => Scale::Sqrt,
            "linear" => Scale::Linear,
            _ => anyhow::bail!("unknown colour scale {name}; use sqrt or linear"),
        })
    }
}

/// A tick on a signed picture's colour bar.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Tick {
    /// The value it marks.
    pub value: f32,
    /// Where on the bar, from 0 (-clip, blue) through 0.5 (zero) to 1 (+clip, red).
    pub position: f32,
    /// The value in engineering notation, three significant digits and an exponent that is a
    /// multiple of three: "−92.5e-9", "1.2e-6", "0", "370".
    pub label: String,
    /// The same with an SI prefix and a space, for a unit to follow: "−92.5 n" (then "m/s"
    /// makes "−92.5 nm/s"), "370 " and "0 ".
    pub si: String,
}

/// The ticks of a colour bar from -`clip` to +`clip`: the ends, the half points and zero.
/// With [`Scale::Sqrt`] the half points mark ±clip/4, since the colour follows √|value|;
/// with [`Scale::Linear`], ±clip/2. Without a positive clip, zero alone.
pub fn ticks(clip: f32, scale: Scale) -> Vec<Tick> {
    if !(clip > 0.0 && clip.is_finite()) {
        return vec![tick(0.0, 0.5)];
    }
    let half = match scale {
        Scale::Sqrt => clip / 4.0,
        Scale::Linear => clip / 2.0,
    };
    vec![
        tick(-clip, 0.0),
        tick(-half, 0.25),
        tick(0.0, 0.5),
        tick(half, 0.75),
        tick(clip, 1.0),
    ]
}

fn tick(value: f32, position: f32) -> Tick {
    let (label, si) = engineering(value as f64);
    Tick {
        value,
        position,
        label,
        si,
    }
}

/// `v` in engineering notation, and with an SI prefix and a space instead of the exponent
/// (e-notation where there is no prefix); three significant digits, a minus sign for
/// negatives.
fn engineering(v: f64) -> (String, String) {
    if v == 0.0 || !v.is_finite() {
        return ("0".into(), "0 ".into());
    }
    let sign = if v < 0.0 { "−" } else { "" };
    let a = v.abs();
    let mut exponent = (a.log10() / 3.0).floor() as i32 * 3;
    let mut mantissa = a / 10f64.powi(exponent);
    // Three significant digits; a mantissa that rounds up to 1000 moves to the next prefix.
    let digits = |m: f64| (2 - m.log10().floor() as i32).max(0) as usize;
    let mut text = format!("{:.*}", digits(mantissa), mantissa);
    if text.parse::<f64>().is_ok_and(|m| m >= 1000.0) {
        exponent += 3;
        mantissa /= 1000.0;
        text = format!("{:.*}", digits(mantissa), mantissa);
    }
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    const PREFIXES: [&str; 17] = [
        "y", "z", "a", "f", "p", "n", "µ", "m", "", "k", "M", "G", "T", "P", "E", "Z", "Y",
    ];
    let label = if exponent == 0 {
        format!("{sign}{text}")
    } else {
        format!("{sign}{text}e{exponent}")
    };
    let si = match usize::try_from(exponent / 3 + 8)
        .ok()
        .and_then(|i| PREFIXES.get(i))
    {
        Some(prefix) => format!("{sign}{text} {prefix}"),
        None => format!("{label} "),
    };
    (label, si)
}

/// Draws a section, scaled up by a whole number so its longer side is about 512 pixels.
pub fn write_section(path: &Path, s: &Section) -> Result<()> {
    let scale = (512 / s.width.max(s.height)).max(1);
    let (w, h) = (s.width * scale, s.height * scale);
    let pixels = section_rgba(s);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let p = (y / scale) * s.width + x / scale;
            rgb[(y * w + x) * 3..][..3].copy_from_slice(&pixels[p * 4..p * 4 + 3]);
        }
    }
    write_png(path, w, h, &rgb)
}

/// A gather's colours, RGBA: one column per receiver and `rows` rows spread over all
/// `samples`, time running down. Only the first `recorded` samples are drawn; the rest stay
/// pale grey. Each trace is scaled to its own peak so far (but not by more than 1000 times
/// the gather's peak), so late, weak arrivals show.
pub fn gather_rgba(
    receivers: usize,
    samples: usize,
    recorded: usize,
    data: &[f32],
    rows: usize,
) -> Vec<u8> {
    let recorded = recorded.min(samples);
    let peak = |t: &[f32]| t.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let traces: Vec<&[f32]> = data
        .chunks(samples.max(1))
        .map(|t| &t[..recorded])
        .collect();
    let global = traces
        .iter()
        .map(|t| peak(t))
        .fold(f32::MIN_POSITIVE, f32::max);
    let scales: Vec<f32> = traces
        .iter()
        .map(|t| 1.0 / peak(t).max(1e-3 * global))
        .collect();
    let mut rgba = Vec::with_capacity(receivers * rows * 4);
    for y in 0..rows {
        let m = y * samples / rows.max(1);
        for r in 0..receivers {
            if m < recorded {
                let c = diverging(traces[r][m] * scales[r]);
                rgba.extend(c.map(|c| (c * 255.0).round() as u8));
            } else {
                rgba.extend([236, 236, 236]);
            }
            rgba.push(255);
        }
    }
    rgba
}

/// Draws a gather: up to 8 pixels per receiver and up to 1000 rows.
pub fn write_gather(path: &Path, receivers: usize, samples: usize, data: &[f32]) -> Result<()> {
    let col = (600 / receivers).clamp(1, 8);
    let rows = samples.min(1000);
    let pixels = gather_rgba(receivers, samples, samples, data, rows);
    let (w, h) = (receivers * col, rows);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let p = y * receivers + x / col;
            rgb[(y * w + x) * 3..][..3].copy_from_slice(&pixels[p * 4..p * 4 + 3]);
        }
    }
    write_png(path, w, h, &rgb)
}

/// RGBA pixels as a PNG file in memory.
pub fn png_rgba(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(out)
}

fn write_png(path: &Path, w: usize, h: usize, rgb: &[u8]) -> Result<()> {
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_follow_the_sign_and_saturate() {
        assert_eq!(diverging(0.0), [1.0, 1.0, 1.0]);
        assert_eq!(diverging(1.0), [1.0, 0.0, 0.0]);
        assert_eq!(diverging(-1.0), [0.0, 0.0, 1.0]);
        assert_eq!(diverging(7.0), diverging(1.0));
        assert_eq!(diverging(f32::NAN), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn model_and_signed_colours() {
        let rgba = sequential_rgba(&[1000.0, 2000.0, 3000.0, 5000.0], 1000.0, 3000.0);
        assert_eq!(&rgba[..4], &[68, 1, 84, 255]);
        assert_eq!(&rgba[8..12], &[253, 231, 37, 255]);
        assert_eq!(&rgba[12..16], &rgba[8..12], "saturates above hi");
        // Lightness rises along the scale.
        let light = |c: &[u8]| c[0] as u32 + c[1] as u32 + c[2] as u32;
        assert!(light(&rgba[..4]) < light(&rgba[4..8]) && light(&rgba[4..8]) < light(&rgba[8..12]));
        let rgba = signed_rgba(&[-2.0, -1.0, 0.0, 0.5], 2.0);
        assert_eq!(&rgba[..4], &[0, 0, 255, 255]);
        assert_eq!(
            &rgba[4..8],
            &[128, 128, 255, 255],
            "linear, not a square root"
        );
        assert_eq!(&rgba[8..12], &[255, 255, 255, 255]);
    }

    #[test]
    fn ticks_sit_where_their_colours_are() {
        let t = ticks(2e-6, Scale::Sqrt);
        let values: Vec<f32> = t.iter().map(|t| t.value).collect();
        assert_eq!(values, [-2e-6, -0.5e-6, 0.0, 0.5e-6, 2e-6]);
        let positions: Vec<f32> = t.iter().map(|t| t.position).collect();
        assert_eq!(positions, [0.0, 0.25, 0.5, 0.75, 1.0]);
        // Each tick's position is where section_rgba puts its value's colour on the bar.
        for t in &t {
            let shade = [1.0];
            let section = Section {
                width: 1,
                height: 1,
                values: &[t.value],
                clip: 2e-6,
                shade: &shade,
            };
            let bar: Vec<f32> = vec![2.0 * t.position - 1.0];
            assert_eq!(section_rgba(&section), signed_rgba(&bar, 1.0), "{t:?}");
        }
        let labels: Vec<&str> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["−2e-6", "−500e-9", "0", "500e-9", "2e-6"]);
        let si: Vec<&str> = t.iter().map(|t| t.si.as_str()).collect();
        assert_eq!(si, ["−2 µ", "−500 n", "0 ", "500 n", "2 µ"]);
        // Linear: the half points are half the clip.
        let t = ticks(3.0e4, Scale::Linear);
        assert_eq!(t[3].value, 1.5e4);
        assert_eq!((t[3].label.as_str(), t[3].si.as_str()), ("15e3", "15 k"));
        for t in &t {
            let bar: Vec<f32> = vec![2.0 * t.position - 1.0];
            assert_eq!(
                signed_rgba(&[t.value], 3.0e4),
                signed_rgba(&bar, 1.0),
                "{t:?}"
            );
        }
        // Nothing to scale: zero alone.
        assert_eq!(ticks(0.0, Scale::Sqrt).len(), 1);
        assert_eq!(ticks(f32::NAN, Scale::Linear)[0].label, "0");
        assert!(Scale::parse("log").is_err());
        assert_eq!(Scale::parse("sqrt").unwrap(), Scale::Sqrt);
    }

    #[test]
    fn engineering_notation() {
        let e = |v: f64| engineering(v);
        assert_eq!(e(3.7134e-7), ("371e-9".into(), "371 n".into()));
        assert_eq!(e(-9.2835e-8), ("−92.8e-9".into(), "−92.8 n".into()));
        assert_eq!(e(1.0), ("1".into(), "1 ".into()));
        assert_eq!(e(2.5), ("2.5".into(), "2.5 ".into()));
        assert_eq!(e(999.7), ("1e3".into(), "1 k".into()), "rounds up a prefix");
        assert_eq!(e(0.0012345), ("1.23e-3".into(), "1.23 m".into()));
        assert_eq!(e(123456.0), ("123e3".into(), "123 k".into()));
        assert_eq!(
            e(1e-30),
            ("1e-30".into(), "1e-30 ".into()),
            "no prefix that small"
        );
    }

    /// FNV-1a, 64 bits: a hash that stays the same across Rust releases and machines.
    fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// A PNG's size and pixels, hashed: decoded, so a new encoder changes nothing.
    fn pixels_hash(path: &Path) -> (u32, u32, u64) {
        let file = std::io::BufReader::new(File::open(path).unwrap());
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let bytes = &buf[..info.buffer_size()];
        (info.width, info.height, fnv(bytes.iter().copied()))
    }

    /// The command line's pictures stay as they were, bit for bit: the snapshot and gather PNGs
    /// of a small run (layers, a sphere, the absorbing layers' shading, a free surface), and a
    /// section of every kind of value, pinned by hashes of their pixels taken before the web
    /// page's colour maps came in (2026-11-29). The page may draw differently; these may not.
    #[test]
    fn the_command_lines_pictures_stay_as_they_were() {
        use crate::config::Config;
        use crate::simulation::Simulation;
        const RUN: &str = r#"
            [grid]
            points = [64, 1, 48]
            spacing = 10.0
            [time]
            duration = 0.15
            [boundary]
            pml_width = 10
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1000.0
            rho = 2000.0
            [[model.layer]]
            top = 200.0
            vp = 3000.0
            vs = 1700.0
            rho = 2300.0
            [[model.sphere]]
            center = [430.0, 0.0, 300.0]
            radius = 50.0
            vp = 3500.0
            vs = 2000.0
            rho = 2400.0
            [[source]]
            position = [300.0, 0.0, 120.0]
            explosion = 1e9
            wavelet = { kind = "ricker", frequency = 15.0 }
            [receivers]
            components = ["vx", "vz"]
            [[receivers.line]]
            from = [110.0, 0.0, 0.0]
            to = [520.0, 0.0, 0.0]
            count = 42
            [[snapshot]]
            field = "vz"
            plane = "xz"
            interval = 0.05
            [[snapshot]]
            field = "vx"
            plane = "xy"
            at = 50.0
            interval = 0.075
        "#;
        let dir = std::env::temp_dir().join(format!("vibe-rations-pin-{}", std::process::id()));
        let cfg = Config::from_toml(RUN).unwrap();
        let mut sim = Simulation::new(&cfg, Path::new(".")).unwrap();
        sim.run(Some(&dir), false).unwrap();
        sim.write_outputs(&dir).unwrap();
        // Every kind of value, on shades from white to the darkest a model gives.
        let values: Vec<f32> = (0..64 * 8)
            .map(|i| match i % 67 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                k => (k as f32 - 33.0) * 0.07,
            })
            .collect();
        let shade: Vec<f32> = (0..64 * 8)
            .map(|i| 1.0 - 0.45 * (i % 13) as f32 / 12.0)
            .collect();
        let section = Section {
            width: 64,
            height: 8,
            values: &values,
            clip: 1.5,
            shade: &shade,
        };
        write_section(&dir.join("every-value.png"), &section).unwrap();

        let mut got = Vec::new();
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .chain(std::fs::read_dir(dir.join("snapshots")).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "png"))
            .collect();
        paths.sort();
        for p in &paths {
            let (w, h, hash) = pixels_hash(p);
            got.push(format!(
                "{} {w}x{h} {hash:016x}",
                p.file_name().unwrap().to_string_lossy()
            ));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let expected = [
            "every-value.png 512x64 b61c77e2c02366a5",
            "vx_xy5_000058.png 512x8 aebe0d963a5ad025",
            "vx_xy5_000116.png 512x8 0cd60a874a4d9aa5",
            "vz_xz0_000038.png 512x384 0173ed14e792bda5",
            "vz_xz0_000076.png 512x384 118a0fcfc3e03925",
            "vz_xz0_000114.png 512x384 70f1fa297ef2e9a5",
            "vx_gather.png 336x116 3e8aa80c87eff8b5",
            "vz_gather.png 336x116 e670f3b1e13ee6a5",
        ];
        assert_eq!(got, expected, "{}", got.join("\n"));
    }

    fn size(path: &Path) -> (u32, u32) {
        let file = std::io::BufReader::new(File::open(path).unwrap());
        let reader = png::Decoder::new(file).read_info().unwrap();
        (reader.info().width, reader.info().height)
    }

    #[test]
    fn scales_sections_up_and_fits_gathers() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let values = vec![0.5f32; 40 * 20];
        let shade = vec![1.0f32; 40 * 20];
        let section = Section {
            width: 40,
            height: 20,
            values: &values,
            clip: 1.0,
            shade: &shade,
        };
        write_section(&dir.join("s.png"), &section).unwrap();
        // 512 / 40 = 12 times larger.
        assert_eq!(size(&dir.join("s.png")), (480, 240));
        // Three receivers get 8 pixels each; 2000 samples fold into 1000 rows.
        write_gather(&dir.join("g.png"), 3, 2000, &vec![1.0; 6000]).unwrap();
        assert_eq!(size(&dir.join("g.png")), (24, 1000));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn gathers_leave_unrecorded_samples_pale() {
        // Two receivers, four samples, two recorded; one row per sample.
        let data = [1.0, -1.0, 9.0, 9.0, 0.5, 0.0, 9.0, 9.0];
        let px = gather_rgba(2, 4, 2, &data, 4);
        assert_eq!(px.len(), 2 * 4 * 4);
        let at = |row: usize, col: usize| &px[(row * 2 + col) * 4..][..4];
        assert_eq!(at(0, 0), &[255, 0, 0, 255]); // +peak: red
        assert_eq!(at(1, 0), &[0, 0, 255, 255]); // -peak: blue
        assert_eq!(at(0, 1), &[255, 0, 0, 255]); // scaled to its own peak
        assert_eq!(at(2, 0), &[236, 236, 236, 255]); // not recorded yet
    }
}
