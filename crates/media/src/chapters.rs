//! MP4 Nero chapter lists and Matroska chapter atoms. Skip the media payloads.
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};
type Chapters = Vec<(f64, String)>;
fn number(r: &mut impl Read, n: usize) -> Option<u64> {
    let mut b = [0; 8];
    r.read_exact(b.get_mut(8usize.checked_sub(n)?..)?).ok()?;
    Some(u64::from_be_bytes(b))
}
fn vint(r: &mut impl Read, id: bool) -> Option<u64> {
    let first = number(r, 1)? as u8;
    let n = first.leading_zeros() as usize;
    if n >= 8 {
        return None;
    }
    let head = if id { first } else { first ^ (128 >> n) };
    Some((u64::from(head) << (8 * n)) | number(r, n)?)
}
pub fn read(path: &Path) -> Option<Chapters> {
    let file = File::open(path).ok()?;
    let end = file.metadata().ok()?.len();
    let mut r = BufReader::new(file);
    let mkv = number(&mut r, 4)? == 0x1a45dfa3;
    r.rewind().ok()?;
    let mut out = vec![];
    // Descend only into known containers, skipping all clusters and mdat boxes.
    for _ in 0..32768 {
        let at = r.stream_position().ok()?;
        if at >= end || out.len() >= 512 {
            break;
        }
        let (tag, size) = if mkv {
            (vint(&mut r, true)?, vint(&mut r, false)?)
        } else {
            let len = number(&mut r, 4)?;
            let tag = number(&mut r, 4)?;
            (
                tag,
                if len == 1 {
                    number(&mut r, 8)?.checked_sub(16)?
                } else {
                    len.checked_sub(8)?
                },
            )
        };
        if matches!(
            tag,
            0x18538067 | 0x1043a770 | 0x45b9 | 0x6d6f6f76 | 0x75647461
        ) {
            continue;
        }
        let stop = r.stream_position().ok()?.checked_add(size)?;
        if stop > end {
            break;
        }
        if matches!(tag, 0xb6 | 0x6368706c) && size <= 1024 * 1024 {
            let mut data = vec![0; size as usize];
            r.read_exact(&mut data).ok()?;
            if mkv {
                if let Some(ch) = atom(&data) {
                    out.push(ch);
                }
            } else {
                return nero(&data);
            }
        } else if !out.is_empty() && tag == 0x1f43b675 {
            break;
        }
        r.seek(SeekFrom::Start(stop)).ok()?;
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(out)
}
fn atom(mut bytes: &[u8]) -> Option<(f64, String)> {
    let mut t = None;
    let mut title = String::new();
    while !bytes.is_empty() {
        let tag = vint(&mut bytes, true)?;
        let len = vint(&mut bytes, false)? as usize;
        let mut data = bytes.get(..len)?;
        bytes = &bytes[len..];
        match tag {
            0x91 => t = Some(number(&mut data, len)? as f64 / 1e9),
            0x80 if vint(&mut data, true) == Some(0x85) => {
                let n = vint(&mut data, false)? as usize;
                title = String::from_utf8_lossy(data.get(..n.min(256))?).into_owned();
            }
            _ => {}
        }
    }
    Some((t?, title))
}
fn nero(mut data: &[u8]) -> Option<Chapters> {
    data = data.get(if *data.first()? == 1 { 8 } else { 4 }..)?;
    let mut result = vec![];
    for _ in 0..number(&mut data, 1)? {
        let t = number(&mut data, 8)? as f64 / 1e7;
        let n = number(&mut data, 1)? as usize;
        result.push((t, String::from_utf8_lossy(data.get(..n)?).into_owned()));
        data = &data[n..];
    }
    Some(result)
}
#[test]
fn container_time_units() {
    assert_eq!(
        nero(b"\0\0\0\0\x01\0\0\0\0\0\x98\x96\x80\x03One").unwrap(),
        [(1., "One".into())]
    );
    assert_eq!(
        atom(b"\x91\x84\x3b\x9a\xca\0\x80\x85\x85\x83One"),
        Some((1., "One".into()))
    );
    assert!(atom(b"\x91\x87").is_none());
}
