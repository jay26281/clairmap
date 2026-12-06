//! 属性（ADR-0038 D84 第 3 点）：Info 字典与 XMP 里同类的字段。不碰引擎：XMP 是解出的字节，Info 由引擎门面给。
//!
//! | Info | XMP | `metadata.name` |
//! |---|---|---|
//! | `Title` | `dc:title` | `title` / `xmp.title` |
//! | `Author` | `dc:creator` | `author` / `xmp.author` |
//! | `Subject` | `dc:description` | `subject` / `xmp.subject` |
//! | `Keywords` | `pdf:Keywords`、`dc:subject` | `keywords` / `xmp.keywords` |
//! | `Creator` | `xmp:CreatorTool` | `application` / `xmp.application` |
//! | `Producer` | `pdf:Producer` | `producer` / `xmp.producer` |
//! | `CreationDate` | `xmp:CreateDate` | `created` / `xmp.created` |
//! | `ModDate` | `xmp:ModifyDate` | `modified` / `xmp.modified` |
//!
//! 名字与 Office 的文档属性一致（`title`、`author`、`created`、`modified`、`application`）。Info 里的其他键（自定义属性，
//! 如 `Company`）为 `info.<键名>`。XMP 用 quick-xml 读，不展开实体、不取外部资源。

use quick_xml::Reader;
use quick_xml::events::Event;

/// XMP 至多读这么多字节（再长的截掉，不解）。
pub(crate) const XMP_MAX_BYTES: usize = 4 << 20;
/// 一个 XMP 字段至多这么多项（`rdf:Bag` / `rdf:Seq` 的成员）。
const XMP_MAX_ITEMS: usize = 256;
/// Info 字典里至多读这么多个自定义键。
pub(crate) const INFO_MAX_CUSTOM: usize = 64;

/// Info 标准键 → `metadata.name`。
pub(crate) fn info_name(key: &str) -> Option<&'static str> {
    Some(match key {
        "Title" => "title",
        "Author" => "author",
        "Subject" => "subject",
        "Keywords" => "keywords",
        "Creator" => "application",
        "Producer" => "producer",
        "CreationDate" => "created",
        "ModDate" => "modified",
        "Trapped" => "trapped",
        _ => return None,
    })
}

/// XMP 属性（带前缀的限定名）→ `metadata.name` 去掉 `xmp.` 的部分。
fn xmp_name(qualified: &[u8]) -> Option<&'static str> {
    Some(match qualified {
        b"dc:title" => "title",
        b"dc:creator" => "author",
        b"dc:description" => "subject",
        b"dc:subject" | b"pdf:Keywords" => "keywords",
        b"xmp:CreatorTool" | b"xap:CreatorTool" => "application",
        b"pdf:Producer" => "producer",
        b"xmp:CreateDate" | b"xap:CreateDate" => "created",
        b"xmp:ModifyDate" | b"xap:ModifyDate" => "modified",
        _ => return None,
    })
}

/// 从 XMP 包里取同类字段：`(名字, 值)`，名字带 `xmp.` 前缀；多项的（作者、关键词）用 `; ` 连接；同名的只留第一个。
/// 解析出错时返回出错前已经取到的。
pub(crate) fn xmp_fields(xml: &[u8]) -> Vec<(String, String)> {
    let xml = &xml[..xml.len().min(XMP_MAX_BYTES)];
    let text = String::from_utf8_lossy(xml);
    let mut reader = Reader::from_str(&text);
    {
        let config = reader.config_mut();
        config.trim_text(false);
        config.expand_empty_elements = true;
    }
    let mut found: Vec<(String, String)> = Vec::new();
    let push = |name: &str, value: String, found: &mut Vec<(String, String)>| {
        let value = value.trim().to_string();
        let key = format!("xmp.{name}");
        if !value.is_empty() && !found.iter().any(|(existing, _)| *existing == key) {
            found.push((key, value));
        }
    };
    // 当前属性：名字、所在深度、已取到的项、正在读的文本。
    let mut current: Option<(&'static str, usize, Vec<String>, String)> = None;
    let mut depth = 0_usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => {
                depth += 1;
                let name = element.name();
                let name = name.as_ref();
                if current.is_none() {
                    if let Some(mapped) = xmp_name(name) {
                        current = Some((mapped, depth, Vec::new(), String::new()));
                    } else if name == b"rdf:Description" {
                        // 简写形式：属性写在 rdf:Description 的属性上。
                        let mut attributes = element.attributes();
                        attributes.with_checks(false);
                        for attribute in attributes.flatten() {
                            if let Some(mapped) = xmp_name(attribute.key.as_ref()) {
                                push(mapped, decode_entities(&attribute.value), &mut found);
                            }
                        }
                    }
                } else if name == b"rdf:li"
                    && let Some((_, _, _, text)) = current.as_mut()
                {
                    text.clear();
                }
            }
            Ok(Event::End(element)) => {
                if let Some((mapped, at, items, text)) = current.as_mut() {
                    if element.name().as_ref() == b"rdf:li" {
                        let item = text.trim().to_string();
                        if !item.is_empty() && items.len() < XMP_MAX_ITEMS {
                            items.push(item);
                        }
                        text.clear();
                    } else if depth == *at {
                        let value = if items.is_empty() {
                            std::mem::take(text)
                        } else {
                            items.join("; ")
                        };
                        let mapped = *mapped;
                        current = None;
                        push(mapped, value, &mut found);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Text(raw)) => {
                if let Some((_, _, _, text)) = current.as_mut() {
                    text.push_str(&decode_entities(raw.as_ref()));
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if let Some((_, _, _, text)) = current.as_mut() {
                    push_reference(text, reference.as_ref());
                }
            }
            Ok(Event::CData(data)) => {
                if let Some((_, _, _, text)) = current.as_mut() {
                    text.push_str(&String::from_utf8_lossy(data.as_ref()));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    found
}

/// 解一段 XML 文本里的实体（预定义实体与字符引用），其余原样保留。
fn decode_entities(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(text.len());
    let mut rest: &str = &text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        match tail.find(';') {
            Some(semi) if semi <= 32 => {
                push_reference(&mut out, &tail.as_bytes()[..semi]);
                rest = &tail[semi + 1..];
            }
            _ => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 预定义实体与字符引用解出，其余原样保留（不展开自定义实体）。
fn push_reference(buffer: &mut String, name: &[u8]) {
    let name = String::from_utf8_lossy(name);
    let resolved = match name.as_ref() {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "apos" => Some('\''),
        "quot" => Some('"'),
        other => other.strip_prefix('#').and_then(|number| {
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => number.parse::<u32>().ok(),
            };
            code.map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        }),
    };
    match resolved {
        Some(c) => buffer.push(c),
        None => {
            buffer.push('&');
            buffer.push_str(&name);
            buffer.push(';');
        }
    }
}

/// PDF 日期串（`D:YYYYMMDDHHmmSSOHH'mm`，后面的部分可省）→ Unix 毫秒。年份不合理或格式不对时为 `None`。
pub(crate) fn pdf_date_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    let text = text.strip_prefix("D:").unwrap_or(text);
    let digits: Vec<u32> = text
        .chars()
        .take_while(char::is_ascii_digit)
        .filter_map(|c| c.to_digit(10))
        .collect();
    let field = |from: usize, len: usize, default: u32| -> u32 {
        if digits.len() >= from + len {
            digits[from..from + len]
                .iter()
                .fold(0, |acc, d| acc * 10 + d)
        } else {
            default
        }
    };
    if digits.len() < 4 {
        return None;
    }
    let year = field(0, 4, 0);
    let month = field(4, 2, 1);
    let day = field(6, 2, 1);
    let hour = field(8, 2, 0);
    let minute = field(10, 2, 0);
    let second = field(12, 2, 0);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let rest = &text[digits.len().min(text.len())..];
    let offset_minutes: i64 = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let numbers: Vec<i64> = rest[1..]
                .split(|c: char| !c.is_ascii_digit())
                .filter(|part| !part.is_empty())
                .take(2)
                .filter_map(|part| part.parse().ok())
                .collect();
            let minutes =
                numbers.first().copied().unwrap_or(0) * 60 + numbers.get(1).copied().unwrap_or(0);
            if sign == '-' { -minutes } else { minutes }
        }
        _ => 0,
    };
    let days = days_from_civil(i64::from(year), i64::from(month), i64::from(day));
    let seconds = days * 86_400
        + i64::from(hour) * 3_600
        + i64::from(minute) * 60
        + i64::from(second.min(59))
        - offset_minutes * 60;
    seconds.checked_mul(1_000)
}

/// 公历日期 → 自 1970-01-01 起的天数（Howard Hinnant 的算法）。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-004（XMP 里与 Info 同类的字段：标题、作者、关键词、生成器、创建工具、日期；简写的属性形式也认）
    #[test]
    fn prs_004_xmp_fields_cover_info_counterparts() {
        let xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" pdf:Producer="Skia/PDF &amp; co">
<dc:title><rdf:Alt><rdf:li xml:lang="x-default">季度报告</rdf:li></rdf:Alt></dc:title>
<dc:creator><rdf:Seq><rdf:li>张三</rdf:li><rdf:li>李四</rdf:li></rdf:Seq></dc:creator>
<xmp:CreatorTool>WPS 文字</xmp:CreatorTool>
<xmp:CreateDate>2024-01-02T03:04:05+08:00</xmp:CreateDate>
<pdf:Keywords>内部</pdf:Keywords>
<xmp:Other>ignored</xmp:Other>
</rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        let fields = xmp_fields(xmp.as_bytes());
        let get = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(get("xmp.producer"), Some("Skia/PDF & co"));
        assert_eq!(get("xmp.title"), Some("季度报告"));
        assert_eq!(get("xmp.author"), Some("张三; 李四"));
        assert_eq!(get("xmp.application"), Some("WPS 文字"));
        assert_eq!(get("xmp.created"), Some("2024-01-02T03:04:05+08:00"));
        assert_eq!(get("xmp.keywords"), Some("内部"));
        assert_eq!(fields.len(), 6);
    }

    // REQ: PRS-004（PDF 日期串换成 Unix 毫秒，带时区）
    #[test]
    fn prs_004_pdf_dates_convert_to_unix_ms() {
        assert_eq!(pdf_date_ms("D:19700101000000Z"), Some(0));
        assert_eq!(
            pdf_date_ms("D:20240102030405+08'00'"),
            Some(1_704_135_845_000)
        );
        assert_eq!(pdf_date_ms("D:2024"), Some(1_704_067_200_000));
        assert_eq!(pdf_date_ms("garbage"), None);
    }
}
