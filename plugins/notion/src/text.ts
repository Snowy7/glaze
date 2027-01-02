// The plugin engine has no TextEncoder or TextDecoder.
export function encode(text: string): Uint8Array {
  const out: number[] = [];
  for (const ch of text) {
    const c = ch.codePointAt(0)!;
    if (c < 0x80) out.push(c);
    else if (c < 0x800) out.push(0xc0 | c >> 6, 0x80 | c & 63);
    else if (c < 0x10000) out.push(0xe0 | c >> 12, 0x80 | c >> 6 & 63, 0x80 | c & 63);
    else out.push(0xf0 | c >> 18, 0x80 | c >> 12 & 63, 0x80 | c >> 6 & 63, 0x80 | c & 63);
  }
  return Uint8Array.from(out);
}
export function decode(b: Uint8Array): string {
  const parts: string[] = [];
  let units: number[] = [];
  for (let i = 0; i < b.length;) {
    const a = b[i++]!;
    let c = a;
    if (a >= 0xf0) c = (a & 7) << 18 | (b[i++]! & 63) << 12 | (b[i++]! & 63) << 6 | b[i++]! & 63;
    else if (a >= 0xe0) c = (a & 15) << 12 | (b[i++]! & 63) << 6 | b[i++]! & 63;
    else if (a >= 0xc0) c = (a & 31) << 6 | b[i++]! & 63;
    if (c > 0xffff) { c -= 0x10000; units.push(0xd800 | c >> 10, 0xdc00 | c & 1023); } else units.push(c);
    if (units.length > 4000) { parts.push(String.fromCharCode(...units)); units = []; }
  }
  parts.push(String.fromCharCode(...units));
  return parts.join('');
}
