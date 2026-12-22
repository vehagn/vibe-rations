//! What a run's wavefield, model and traces are answered with: pictures as PNGs, or the values
//! they are drawn from (`format=f32`), which the page colours itself.

use super::http::{Error, F32, Query, Reply, conflict, f32_bytes};
use super::{Run, State};
use crate::view::{VOLUME_BLOCKS, View};

/// A run's wavefield, while the server holds it.
fn live(state: &mut State) -> Result<&mut View, Error> {
    state.view.as_mut().ok_or_else(|| {
        conflict("this run's wavefield is no longer in memory; its outputs can still be fetched")
    })
}

/// A section of the wavefield (`field`, `plane`, `index`): a PNG at `gain` in the colour map
/// asked for, or its values.
pub(super) fn section(run: &Run, query: &Query) -> Result<Reply, Error> {
    run.pictured();
    let mut st = run.state();
    let view = live(&mut st)?;
    let index = query.whole("index", 0)?;
    let field = query.text("field", "vz");
    let plane = query.text("plane", "xz");
    if query.raw()? {
        let v = view.section_values(field, plane, index)?;
        return Ok(Reply::Bytes(
            F32,
            f32_bytes(&v.slice.values),
            vec![
                ("X-Width", v.slice.width.to_string()),
                ("X-Height", v.slice.height.to_string()),
                ("X-Clip", v.clip.to_string()),
                ("X-Peak", view.peak().to_string()),
            ],
        ));
    }
    let gain = query.number("gain", 1.0)? as f32;
    let frame = view.section(field, plane, index, gain, query.map()?)?;
    Ok(Reply::Bytes(
        "image/png",
        frame.png()?,
        vec![("X-Clip", frame.clip.to_string())],
    ))
}

/// The model under a section (`plane`, `index`): its shade, then vp, vs and ρ, as values.
pub(super) fn underlay(run: &Run, query: &Query) -> Result<Reply, Error> {
    let mut st = run.state();
    let view = live(&mut st)?;
    let index = query.whole("index", 0)?;
    let u = view.underlay(query.text("plane", "xz"), index)?;
    let mut body = f32_bytes(&u.shade);
    for values in [&u.vp, &u.vs, &u.rho] {
        body.extend(f32_bytes(values));
    }
    Ok(Reply::Bytes(
        F32,
        body,
        vec![
            ("X-Width", u.width.to_string()),
            ("X-Height", u.height.to_string()),
        ],
    ))
}

/// |v| over the grid in at most `blocks` blocks, a byte each.
pub(super) fn volume(run: &Run, query: &Query) -> Result<Reply, Error> {
    run.pictured();
    let mut st = run.state();
    let view = live(&mut st)?;
    let v = view.volume(query.whole("blocks", VOLUME_BLOCKS)?)?;
    Ok(Reply::Bytes(
        "application/octet-stream",
        v.values,
        vec![
            ("X-Width", v.shape[0].to_string()),
            ("X-Height", v.shape[1].to_string()),
            ("X-Depth", v.shape[2].to_string()),
            ("X-Stride", v.stride.to_string()),
            ("X-Max", v.max.to_string()),
            ("X-Clip", v.clip.to_string()),
            ("X-Peak", view.peak().to_string()),
        ],
    ))
}

/// An inversion's picture of a `parameter` on a plane (`show`: the model, its update and the
/// rest, as [`crate::view::Pictures::section`] takes them): a PNG.
pub(super) fn model(run: &Run, query: &Query) -> Result<Reply, Error> {
    run.pictured();
    let pictures = run.state().pictures.clone().ok_or_else(|| {
        conflict("this run has no inversion in memory; its outputs can still be fetched")
    })?;
    let frame = pictures.section(
        query.text("parameter", "vs"),
        query.text("show", "model"),
        query.text("plane", "xz"),
        query.whole("index", 0)?,
        query.number("gain", 1.0)? as f32,
        query.map()?,
    )?;
    Ok(Reply::Bytes(
        "image/png",
        frame.png()?,
        vec![
            ("X-Clip", frame.clip.to_string()),
            ("X-Low", frame.low.to_string()),
        ],
    ))
}

/// The traces of a `component` so far: a PNG of `rows` rows, or their values from sample
/// `from` on.
pub(super) fn gather(run: &Run, query: &Query) -> Result<Reply, Error> {
    run.pictured();
    let mut st = run.state();
    let view = live(&mut st)?;
    let component = query.text("component", "vz");
    if query.raw()? {
        let (receivers, samples, recorded, traces) = view.traces(component)?;
        // From sample `from` on, of each trace: what a client following the run lacks.
        let from = query.whole("from", 0)?.min(recorded);
        let values: Vec<f32> = traces
            .chunks(samples.max(1))
            .flat_map(|t| &t[from..recorded])
            .copied()
            .collect();
        return Ok(Reply::Bytes(
            F32,
            f32_bytes(&values),
            vec![
                ("X-Receivers", receivers.to_string()),
                ("X-Samples", samples.to_string()),
                ("X-Recorded", recorded.to_string()),
                ("X-From", from.to_string()),
            ],
        ));
    }
    let rows = query.whole("rows", 600)?;
    Ok(Reply::Bytes(
        "image/png",
        view.gather(component, rows, query.map()?)?.png()?,
        vec![],
    ))
}

/// A component's traces so far as a `.npy` file, named `file` (`vz.npy`, or `vz`).
pub(super) fn traces(run: &Run, file: &str) -> Result<Reply, Error> {
    let mut st = run.state();
    let view = live(&mut st)?;
    let component = file.strip_suffix(".npy").unwrap_or(file);
    Ok(Reply::Bytes(
        "application/octet-stream",
        view.traces_npy(component)?,
        vec![],
    ))
}
