//! 图片自带的元数据（ADR-0037 D71 第 4 点、取舍 S6）：EXIF 的拍摄时间、设备、软件、GPS，PNG 的文本块
//! （tEXt、zTXt、iTXt）。产出 `(属性名, 值)`，由调用方作为 `metadata` 块发出。
//!
//! 属性名：
//!
//! | 名 | 来源 |
//! |---|---|
//! | `exif.datetime_original`、`exif.datetime` | EXIF `DateTimeOriginal`、`DateTime`（原样，如 `2024:05:01 10:00:00`） |
//! | `exif.make`、`exif.model`、`exif.software` | EXIF 设备厂商、型号、软件 |
//! | `exif.gps_latitude`、`exif.gps_longitude` | EXIF GPS，换算成带符号的十进制度（南纬、西经为负，6 位小数） |
//! | `png.text.<关键字>` | PNG 文本块；关键字只留字母、数字与 `_-. `，压缩的解压后至多 [`PNG_TEXT_MAX`] 字节 |
//!
//! GPS 坐标可能是敏感信息：只进 IR，不进任何日志。值都是不可信文本，原样交出（发射器负责截断）。
//!
//! tiff 的 EXIF 由 kamadak-exif 读：它要把整个文件读进内存，所以 tiff 只在不超过 [`TIFF_EXIF_MAX_INPUT`] 时读。

use std::io::{BufRead, Read, Seek, SeekFrom};

use clairmap_contracts::worker::MagicFamily;

/// PNG 单个文本块的值（解压后）上限。
pub(crate) const PNG_TEXT_MAX: usize = 64 << 10;
/// PNG 文本块的个数上限。
const PNG_TEXT_COUNT_MAX: usize = 64;
/// 遍历 PNG 块的个数上限。
const PNG_CHUNK_SCAN_MAX: usize = 100_000;
/// PNG 关键字的长度上限（规范是 1–79 字节）。
const PNG_KEYWORD_MAX: usize = 79;
/// tiff 读 EXIF 的输入大小上限。
pub(crate) const TIFF_EXIF_MAX_INPUT: u64 = 32 << 20;

/// 读元数据。读不出来（没有、损坏、输入读不到）就少几项，不报错。
pub(crate) fn read<R: BufRead + Seek>(
    reader: &mut R,
    family: MagicFamily,
    input_len: u64,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let exif_ok = match family {
        MagicFamily::Jpeg | MagicFamily::Png | MagicFamily::Webp => true,
        MagicFamily::Tiff => input_len <= TIFF_EXIF_MAX_INPUT,
        _ => false,
    };
    if exif_ok && reader.seek(SeekFrom::Start(0)).is_ok() {
        exif_fields(reader, &mut out);
    }
    if family == MagicFamily::Png && reader.seek(SeekFrom::Start(0)).is_ok() {
        png_texts(reader, &mut out);
    }
    out
}

fn exif_fields<R: BufRead + Seek>(reader: &mut R, out: &mut Vec<(String, String)>) {
    use exif::{In, Tag};
    let Ok(exif) = exif::Reader::new().read_from_container(reader) else {
        return;
    };
    let ascii = |tag: Tag| -> Option<String> {
        let field = exif.get_field(tag, In::PRIMARY)?;
        match &field.value {
            exif::Value::Ascii(parts) => {
                let text = parts
                    .iter()
                    .map(|part| {
                        String::from_utf8_lossy(part)
                            .trim_end_matches('\0')
                            .trim()
                            .to_owned()
                    })
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                (!text.is_empty()).then_some(text)
            }
            _ => None,
        }
    };
    for (tag, name) in [
        (Tag::DateTimeOriginal, "exif.datetime_original"),
        (Tag::DateTime, "exif.datetime"),
        (Tag::Make, "exif.make"),
        (Tag::Model, "exif.model"),
        (Tag::Software, "exif.software"),
    ] {
        if let Some(value) = ascii(tag) {
            out.push((name.to_owned(), value));
        }
    }
    let coordinate = |value: Tag, reference: Tag, negative: &str| -> Option<f64> {
        let field = exif.get_field(value, In::PRIMARY)?;
        let exif::Value::Rational(parts) = &field.value else {
            return None;
        };
        if parts.len() != 3 || parts.iter().any(|r| r.denom == 0) {
            return None;
        }
        let degrees = parts[0].to_f64() + parts[1].to_f64() / 60.0 + parts[2].to_f64() / 3600.0;
        let sign = match ascii(reference) {
            Some(r) if r.eq_ignore_ascii_case(negative) => -1.0,
            _ => 1.0,
        };
        degrees.is_finite().then_some(sign * degrees)
    };
    let latitude = coordinate(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S");
    let longitude = coordinate(Tag::GPSLongitude, Tag::GPSLongitudeRef, "W");
    if let (Some(lat), Some(lon)) = (latitude, longitude)
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
    {
        out.push(("exif.gps_latitude".to_owned(), format!("{lat:.6}")));
        out.push(("exif.gps_longitude".to_owned(), format!("{lon:.6}")));
    }
}

/// 逐块走 PNG（跳过数据），收文本块。
fn png_texts<R: Read + Seek>(reader: &mut R, out: &mut Vec<(String, String)>) {
    let mut signature = [0u8; 8];
    if reader.read_exact(&mut signature).is_err() || &signature != b"\x89PNG\r\n\x1A\n" {
        return;
    }
    let mut found = 0;
    for _ in 0..PNG_CHUNK_SCAN_MAX {
        let mut header = [0u8; 8];
        if reader.read_exact(&mut header).is_err() {
            return;
        }
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = [header[4], header[5], header[6], header[7]];
        if &kind == b"IEND" {
            return;
        }
        let text_chunk = matches!(&kind, b"tEXt" | b"zTXt" | b"iTXt");
        if text_chunk
            && found < PNG_TEXT_COUNT_MAX
            && (len as usize) <= PNG_TEXT_MAX + PNG_KEYWORD_MAX + 16
        {
            let mut data = Vec::new();
            if reader
                .by_ref()
                .take(u64::from(len))
                .read_to_end(&mut data)
                .is_err()
                || data.len() != len as usize
            {
                return;
            }
            if let Some((keyword, text)) = text_chunk_value(&kind, &data) {
                out.push((format!("png.text.{keyword}"), text));
                found += 1;
            }
            if reader.seek(SeekFrom::Current(4)).is_err() {
                return;
            }
        } else if reader.seek(SeekFrom::Current(i64::from(len) + 4)).is_err() {
            return;
        }
    }
}

/// 一个文本块的关键字与值。关键字清洗后为空、压缩方法不认识、解压失败：`None`。
fn text_chunk_value(kind: &[u8; 4], data: &[u8]) -> Option<(String, String)> {
    let nul = data.iter().position(|&b| b == 0)?;
    let keyword: String = data[..nul.min(PNG_KEYWORD_MAX)]
        .iter()
        .map(|&b| char::from(b))
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        .collect::<String>()
        .trim()
        .replace(' ', "_");
    if keyword.is_empty() {
        return None;
    }
    let rest = &data[nul + 1..];
    let text = match kind {
        b"tEXt" => latin1(rest),
        b"zTXt" => {
            let (&method, compressed) = rest.split_first()?;
            if method != 0 {
                return None;
            }
            latin1(&inflate(compressed)?)
        }
        _ => {
            // iTXt：压缩标志、压缩方法、语言标签 \0、翻译后的关键字 \0、UTF-8 文本
            let (&flag, rest) = rest.split_first()?;
            let (&method, rest) = rest.split_first()?;
            let lang_end = rest.iter().position(|&b| b == 0)?;
            let rest = &rest[lang_end + 1..];
            let translated_end = rest.iter().position(|&b| b == 0)?;
            let body = &rest[translated_end + 1..];
            match (flag, method) {
                (0, _) => String::from_utf8_lossy(body).into_owned(),
                (1, 0) => String::from_utf8_lossy(&inflate(body)?).into_owned(),
                _ => return None,
            }
        }
    };
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some((keyword, text))
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// zlib 解压，至多 [`PNG_TEXT_MAX`] 字节（多出的截掉；解压炸弹读到上限即停）。
fn inflate(compressed: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(compressed)
        .take(PNG_TEXT_MAX as u64)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0, 0, 0, 0]); // CRC 不核对
        out
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).expect("write");
        encoder.finish().expect("finish")
    }

    // REQ: PRS-012
    #[test]
    fn prs_012_png_text_chunks_become_metadata() {
        let mut png = b"\x89PNG\r\n\x1A\n".to_vec();
        png.extend(chunk(b"IHDR", &[0; 13]));
        png.extend(chunk(b"tEXt", b"Author\0Zhang \xe9"));
        let mut ztxt = b"Comment\0\0".to_vec();
        ztxt.extend(zlib(b"compressed note"));
        png.extend(chunk(b"zTXt", &ztxt));
        png.extend(chunk(b"IDAT", &[1, 2, 3]));
        png.extend(chunk(b"iTXt", "Title\0\0\0zh\0标题\0截图 1".as_bytes()));
        png.extend(chunk(b"tEXt", b"\x01\x02\0no keyword"));
        png.extend(chunk(b"IEND", &[]));
        let out = read(&mut Cursor::new(png), MagicFamily::Png, 0);
        assert_eq!(
            out,
            vec![
                ("png.text.Author".to_owned(), "Zhang é".to_owned()),
                ("png.text.Comment".to_owned(), "compressed note".to_owned()),
                ("png.text.Title".to_owned(), "截图 1".to_owned()),
            ]
        );
    }

    /// 一张只有 EXIF 的 JPEG：IFD0 有 Make，GPS 子目录有南纬 22.5°、东经 114° 0' 36"。
    fn jpeg_with_exif() -> Vec<u8> {
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        // IFD0（偏移 8）：2 项 + 下一个目录 0
        let ifd0_len = 2 + 2 * 12 + 4;
        let make_at = 8 + ifd0_len;
        let gps_at = make_at + 6;
        let entry = |tag: u16, kind: u16, count: u32, value: u32| {
            let mut e = tag.to_le_bytes().to_vec();
            e.extend(kind.to_le_bytes());
            e.extend(count.to_le_bytes());
            e.extend(value.to_le_bytes());
            e
        };
        tiff.extend(2u16.to_le_bytes());
        tiff.extend(entry(0x010F, 2, 6, make_at as u32));
        tiff.extend(entry(0x8825, 4, 1, gps_at as u32));
        tiff.extend(0u32.to_le_bytes());
        tiff.extend(b"Canon\0");
        // GPS IFD：4 项
        let gps_len = 2 + 4 * 12 + 4;
        let lat_at = gps_at + gps_len;
        let lon_at = lat_at + 24;
        tiff.extend(4u16.to_le_bytes());
        tiff.extend(entry(1, 2, 2, u32::from_le_bytes(*b"S\0\0\0")));
        tiff.extend(entry(2, 5, 3, lat_at as u32));
        tiff.extend(entry(3, 2, 2, u32::from_le_bytes(*b"E\0\0\0")));
        tiff.extend(entry(4, 5, 3, lon_at as u32));
        tiff.extend(0u32.to_le_bytes());
        for (num, den) in [(22u32, 1u32), (30, 1), (0, 1), (114, 1), (0, 1), (36, 1)] {
            tiff.extend(num.to_le_bytes());
            tiff.extend(den.to_le_bytes());
        }
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend(((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        jpeg.extend([0xFF, 0xD9]);
        jpeg
    }

    // REQ: PRS-012
    #[test]
    fn prs_012_exif_device_and_gps_become_metadata() {
        let out = read(&mut Cursor::new(jpeg_with_exif()), MagicFamily::Jpeg, 0);
        assert_eq!(
            out,
            vec![
                ("exif.make".to_owned(), "Canon".to_owned()),
                ("exif.gps_latitude".to_owned(), "-22.500000".to_owned()),
                ("exif.gps_longitude".to_owned(), "114.010000".to_owned()),
            ]
        );
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_png_text_bombs_are_capped() {
        let mut png = b"\x89PNG\r\n\x1A\n".to_vec();
        let mut ztxt = b"Bomb\0\0".to_vec();
        ztxt.extend(zlib(&vec![b'a'; 10 << 20]));
        png.extend(chunk(b"zTXt", &ztxt));
        png.extend(chunk(b"IEND", &[]));
        let out = read(&mut Cursor::new(png), MagicFamily::Png, 0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1.len(), PNG_TEXT_MAX);
        // 截断的块、乱码：没有元数据，不 panic
        assert!(
            read(
                &mut Cursor::new(b"\x89PNG\r\n\x1A\n\0\0\x10\0tEXt".to_vec()),
                MagicFamily::Png,
                0
            )
            .is_empty()
        );
        assert!(
            read(
                &mut Cursor::new(vec![0xFF, 0xD8, 0xFF, 0xE1, 0xFF]),
                MagicFamily::Jpeg,
                0
            )
            .is_empty()
        );
    }
}
