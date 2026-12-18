// A configuration carried in the page's address: its text as UTF-8, compressed as raw DEFLATE
// (RFC 1951) by the browser's CompressionStream("deflate-raw") (the WHATWG Compression
// Standard), written in base64url without padding (RFC 4648, section 5), after "#config=".
// The hash never reaches a server, and no library is needed. Nothing here touches the
// document, so Node tests it (web/test/share.test.mjs).

/// The hash's key: `#config=…`. Another key would be another format.
export const KEY = "config";

/// The most UTF-8 a link may open to, 1 MiB. The largest example is 2.9 KiB, so this is over
/// three hundred times any configuration the page ships, and a textarea holds it easily;
/// but a raw DEFLATE stream can expand about a thousandfold (a 258-byte match from two
/// one-bit codes, RFC 1951), so a link of a few hundred KiB could otherwise unpack to
/// hundreds of MiB in the page. Reading stops at this bound, not after: see `inflate`.
export const LIMIT = 1 << 20;

/// The compressed bytes are handed to the decompressor this many at a time. The standard
/// decompresses a whole chunk at once, however far it expands, before the reader sees any
/// of it; a slice of 1 KiB expands to about 1 MiB at most, so a bomb costs the page about
/// the bound and one slice's worth before it is refused.
const SLICE = 1024;

/// Why a link was refused, in words, for the page to say.
export class Refused extends Error {}

/// The base64url payload of a link's hash (`location.hash`: "#config=…"), or null for a hash
/// that holds no configuration.
export function payloadOf(hash) {
  const prefix = `#${KEY}=`;
  return hash.startsWith(prefix) ? hash.slice(prefix.length) : null;
}

/// `text` as a link's payload: UTF-8, raw DEFLATE, base64url without padding. Refuses a text
/// over LIMIT, which no page would open. (TextEncoder writes a lone surrogate, which a
/// textarea can hold, as U+FFFD: the one change a link can make to a text.)
export async function encode(text) {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length > LIMIT) throw new Refused(`the configuration is ${sized(bytes.length)}, over the ${sized(LIMIT)} a link carries`);
  const deflated = new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate-raw"));
  return toBase64url(new Uint8Array(await new Response(deflated).arrayBuffer()));
}

/// The text a link's payload holds. Refuses, saying why, a payload that isn't base64url,
/// isn't raw DEFLATE (cut short, or with bytes after its last block), would unpack to more
/// than `limit` bytes, or isn't UTF-8. `Decompression` is the stream it inflates through
/// (tests count what it gives).
export async function decode(payload, { limit = LIMIT, Decompression = DecompressionStream } = {}) {
  if (!payload) throw new Refused("the link holds no configuration");
  const bytes = await inflate(fromBase64url(payload), limit, Decompression);
  let text;
  try {
    // ignoreBOM: a text that starts with U+FEFF keeps it, as it was written.
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    throw new Refused("its configuration isn't UTF-8 text");
  }
  if (!text.trim()) throw new Refused("the link holds no configuration");
  return text;
}

/// RFC 4648's base64url, without the padding (section 3.2: the length is known here).
export function toBase64url(bytes) {
  let binary = "";
  // In pieces: String.fromCharCode takes its arguments on the stack.
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

/// The bytes of base64url text with or without its padding; refused if it isn't that (a
/// character outside the alphabet, or a length no encoding gives).
export function fromBase64url(text) {
  const bare = text.replace(/={1,2}$/, "");
  if (!/^[A-Za-z0-9_-]*$/.test(bare) || bare.length % 4 === 1) throw new Refused("the link is damaged: its configuration isn't base64url");
  const binary = atob(bare.replaceAll("-", "+").replaceAll("_", "/").padEnd(Math.ceil(bare.length / 4) * 4, "="));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

/// Raw DEFLATE `deflated` inflated, refused once it passes `limit` bytes: fed a slice at a
/// time, so the decompressor never holds much more than the bound, and read as it comes, so
/// the reading stops there.
async function inflate(deflated, limit, Decompression) {
  const stream = new Decompression("deflate-raw");
  const writer = stream.writable.getWriter();
  const reader = stream.readable.getReader();
  // Each write waits for the reader to take what the slice before gave (the transform's
  // backpressure), and fails once the reading has stopped: the reader says why.
  const feeding = (async () => {
    for (let at = 0; at < deflated.length; at += SLICE) await writer.write(deflated.subarray(at, at + SLICE));
    await writer.close();
  })();
  feeding.catch(() => {});
  const chunks = [];
  let size = 0;
  for (;;) {
    let read;
    try {
      read = await reader.read();
    } catch {
      throw new Refused("the link is damaged: its configuration doesn't decompress");
    }
    if (read.done) break;
    size += read.value.byteLength;
    if (size > limit) {
      reader.cancel().catch(() => {});
      throw new Refused(`its configuration unpacks to more than ${sized(limit)}, more than a link may hold`);
    }
    chunks.push(read.value);
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.byteLength;
  }
  return bytes;
}

/// Bytes in KiB or MiB, to two decimals at most: "1 MiB", "0.98 KiB".
const sized = (bytes) => (bytes < 2 ** 20 ? `${+(bytes / 1024).toFixed(2)} KiB` : `${+(bytes / 2 ** 20).toFixed(2)} MiB`);
