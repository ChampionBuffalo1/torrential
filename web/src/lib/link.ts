/** What a pasted link says about its torrent before the engine is asked. */
export type TorrentLink =
  | { kind: "magnet"; hash: string; name: string | null; size: number | null; trackers: number }
  | { kind: "infohash"; hash: string }
  | { kind: "url"; file: string; host: string };

const HEX = /^[0-9a-f]{40}$/i;
const BASE32 = /^[a-z2-7]{32}$/i;
const ALPHABET = "abcdefghijklmnopqrstuvwxyz234567";

function hexOf(base32: string): string {
  let bits = "";
  for (const letter of base32.toLowerCase()) bits += ALPHABET.indexOf(letter).toString(2).padStart(5, "0");
  return bits.replace(/.{4}/g, (nibble) => parseInt(nibble, 2).toString(16));
}

/** A magnet's infohash in hex: its v1 hash, or the digest of its v2 one. */
function magnetHash(topics: string[]): string | null {
  for (const xt of topics) {
    const v1 = xt.match(/^urn:btih:(.+)$/i)?.[1] ?? "";
    if (HEX.test(v1)) return v1.toLowerCase();
    if (BASE32.test(v1)) return hexOf(v1);
  }
  for (const xt of topics) {
    const v2 = xt.match(/^urn:btmh:1220([0-9a-f]{64})$/i)?.[1];
    if (v2) return v2.toLowerCase();
  }
  return null;
}

function magnet(text: string): TorrentLink | null {
  const params = new URLSearchParams(text.slice(text.indexOf("?") + 1));
  const hash = magnetHash(params.getAll("xt"));
  if (!hash) return null;
  const size = Number(params.get("xl"));
  return {
    kind: "magnet",
    hash,
    name: params.get("dn")?.trim() || null,
    size: Number.isSafeInteger(size) && size > 0 ? size : null,
    trackers: params.getAll("tr").length,
  };
}

function torrentUrl(text: string): TorrentLink | null {
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return null;
  }
  if (!/^https?:$/.test(url.protocol) || !/\.torrent$/i.test(url.pathname)) return null;
  const file = url.pathname.slice(url.pathname.lastIndexOf("/") + 1);
  try {
    return { kind: "url", file: decodeURIComponent(file), host: url.host };
  } catch {
    return { kind: "url", file, host: url.host };
  }
}

/** A magnet link, an infohash or a .torrent URL, or null for anything else. */
export function parseLink(text: string): TorrentLink | null {
  const trimmed = text.trim();
  if (/^magnet:\?/i.test(trimmed)) return magnet(trimmed);
  if (HEX.test(trimmed)) return { kind: "infohash", hash: trimmed.toLowerCase() };
  return torrentUrl(trimmed);
}
