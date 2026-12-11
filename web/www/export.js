// The section's picture as a file: the picture with its axes, and around it what the page says
// of it in HTML (its title and time, its colour scales, the key to its marks), drawn on one
// canvas, for a PNG or for each frame of a WebM of the replay.

import { MARKER } from "./plot.js";

/// Room around the whole, in CSS pixels.
const PAD = 16;

/// What goes into a picture's file (CSS pixels):
/// - title, time: the figure's caption, the time right-aligned beside it;
/// - picture: the section's canvas, `width` × `height` CSS pixels at `ratio` canvas pixels each;
/// - legends: [{bar, ticks: [{text, at}], caption}], each a colour scale as the page shows it:
///   `bar` a canvas of the map's colours stretched along the scale, `at` from 0 to 1 along it;
/// - key: [{mark | swatch | line, label}], as app.js's drawKey has it;
/// - look: {font, ink, muted, line, panel}, the page's CSS.
/// @typedef {object} Parts

/// The canvas size, in CSS pixels, that `parts` need: [width, height].
export function measure(parts) {
  const ctx = document.createElement("canvas").getContext("2d");
  return [parts.width + 2 * PAD, compose(ctx, parts, false)];
}

/// Draws `parts` (Parts) on a new canvas at `ratio` pixels per CSS pixel, at least `height`
/// CSS pixels tall (a video's frames keep the first's size): the canvas.
export function render(parts, { height = 0, canvas = document.createElement("canvas") } = {}) {
  const [w, h] = measure(parts);
  const r = parts.ratio;
  const size = [Math.round(w * r), Math.round(Math.max(h, height) * r)];
  if (canvas.width !== size[0] || canvas.height !== size[1]) [canvas.width, canvas.height] = size;
  const ctx = canvas.getContext("2d");
  ctx.setTransform(r, 0, 0, r, 0, 0);
  ctx.fillStyle = parts.look.panel;
  ctx.fillRect(0, 0, w, Math.max(h, height));
  compose(ctx, parts, true);
  return canvas;
}

/// Lays `parts` out from the top, drawing them if `draw`: the height they take.
function compose(ctx, parts, draw) {
  const { width: W, look } = parts;
  const font = (size, weight = 400) => `${weight} ${size}px ${look.font}`;
  let y = PAD;

  // The title, wrapped clear of the time.
  ctx.font = font(13);
  const timeWidth = parts.time ? ctx.measureText(parts.time).width : 0;
  ctx.font = font(14, 600);
  const title = wrap(ctx, parts.title, W - timeWidth - (timeWidth ? 12 : 0));
  if (draw) {
    ctx.textBaseline = "top";
    ctx.textAlign = "left";
    ctx.fillStyle = look.ink;
    title.forEach((line, i) => ctx.fillText(line, PAD, y + 2 + i * 20));
    if (parts.time) {
      ctx.font = font(13);
      ctx.fillStyle = look.muted;
      ctx.textAlign = "right";
      ctx.fillText(parts.time, PAD + W, y + 3);
    }
  }
  y += Math.max(1, title.length) * 20 + 6;

  if (draw) {
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(parts.picture, PAD, y, W, parts.height);
  }
  y += parts.height + 4;

  // Each colour scale as style.css's .legend.scale: at most 400 wide, the bar inset 26.
  for (const legend of parts.legends) {
    const lw = Math.min(W - 32, 400);
    const bw = lw - 52;
    const bx = PAD + (W - bw) / 2;
    y += 4;
    if (draw) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(bx, y, bw, 12, 3);
      ctx.clip();
      ctx.imageSmoothingEnabled = true;
      ctx.drawImage(legend.bar, bx, y, bw, 12);
      ctx.restore();
      ctx.strokeStyle = look.line;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.roundRect(bx + 0.5, y + 0.5, bw - 1, 11, 3);
      ctx.stroke();
      ctx.fillStyle = look.muted;
      ctx.font = font(12);
      ctx.textAlign = "center";
      ctx.textBaseline = "top";
      for (const { text, at } of legend.ticks) {
        const x = bx + at * bw;
        ctx.fillRect(Math.round(x), y + 12, 1, 4);
        ctx.fillText(text, x, y + 17);
      }
    }
    y += 12 + 20;
    ctx.font = font(12);
    const caption = wrap(ctx, legend.caption, lw);
    if (draw) {
      ctx.fillStyle = look.muted;
      ctx.textAlign = "center";
      ctx.textBaseline = "top";
      caption.forEach((line, i) => ctx.fillText(line, PAD + W / 2, y + 2 + i * 16));
    }
    y += caption.length * 16 + 2;
  }

  // The key, in rows centred under the picture, as style.css's .key flows it.
  if (parts.key.length) {
    ctx.font = font(12);
    const items = parts.key.map((item) => ({ ...item, width: 16 + 6 + ctx.measureText(item.label).width }));
    const rows = [];
    for (const item of items) {
      const row = rows.at(-1);
      if (row && row.width + 16 + item.width <= W) {
        row.items.push(item);
        row.width += 16 + item.width;
      } else rows.push({ items: [item], width: item.width });
    }
    y += 4;
    for (const row of rows) {
      let x = PAD + (W - row.width) / 2;
      for (const item of row.items) {
        if (draw) {
          keyMark(ctx, item, x, y + 9, look);
          ctx.fillStyle = look.muted;
          ctx.textAlign = "left";
          ctx.textBaseline = "middle";
          ctx.fillText(item.label, x + 22, y + 9);
        }
        x += item.width + 16;
      }
      y += 22;
    }
  }
  return y + PAD - 4;
}

/// A key's mark, 16 CSS pixels wide, its middle at height `cy`.
function keyMark(ctx, item, x, cy, look) {
  ctx.save();
  if (item.mark) {
    const m = MARKER[item.mark];
    const [bx, by, bw, bh] = m.box.split(" ").map(Number);
    const s = 16 / Math.max(bw, bh);
    ctx.translate(x + 8 - (bx + bw / 2) * s, cy - (by + bh / 2) * s);
    ctx.scale(s, s);
    const path = new Path2D(m.path);
    ctx.fillStyle = m.fill;
    ctx.fill(path);
    ctx.strokeStyle = m.stroke ?? look.panel;
    ctx.lineWidth = 1;
    ctx.stroke(path);
  } else if (item.swatch) {
    ctx.fillStyle = `rgb(${item.swatch.join(" ")})`;
    ctx.fillRect(x + 1, cy - 6, 14, 12);
    ctx.strokeStyle = look.muted;
    ctx.lineWidth = 1;
    ctx.strokeRect(x + 1.5, cy - 5.5, 13, 11);
  } else {
    ctx.strokeStyle = look.ink;
    ctx.lineWidth = 2;
    if (item.line === "dashed") ctx.setLineDash([4, 3]);
    ctx.beginPath();
    ctx.moveTo(x, cy);
    ctx.lineTo(x + 16, cy);
    ctx.stroke();
  }
  ctx.restore();
}

/// `text` in lines at most `width` wide in ctx's font, broken between words.
export function wrap(ctx, text, width) {
  const lines = [];
  for (const word of String(text ?? "").split(/\s+/).filter(Boolean)) {
    const line = lines.at(-1);
    if (line !== undefined && ctx.measureText(`${line} ${word}`).width <= width) lines[lines.length - 1] = `${line} ${word}`;
    else lines.push(word);
  }
  return lines;
}
