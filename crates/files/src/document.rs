//! Search visible document text on the existing search worker, without opening Office.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Cursor, Read},
    path::Path,
};
use windows::{
    Win32::{Data::Xml::XmlLite::*, Foundation::S_FALSE, UI::Shell::SHCreateMemStream},
    core::{Interface, PCWSTR},
};
use zip::ZipArchive;

pub fn contains(
    path: &Path,
    bytes: &[u8],
    phrase: &str,
    cancelled: &impl Fn() -> bool,
) -> Option<Result<bool>> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let wanted: fn(&str) -> bool = match ext.as_str() {
        "docx" => |n| {
            n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footer")
        },
        "pptx" => |n| n.starts_with("ppt/slides/slide"),
        "xlsx" => |n| n == "xl/sharedStrings.xml" || n.starts_with("xl/worksheets/sheet"),
        "odt" => |n| n == "content.xml",
        _ => return None,
    };
    Some(search(bytes, wanted, phrase, cancelled))
}

fn search(
    bytes: &[u8],
    wanted: fn(&str) -> bool,
    phrase: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<bool> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 4096, "Too many document parts");
    let mut remaining = 24u64 << 20;
    let mut xml = Vec::new();
    for index in 0..zip.len() {
        if cancelled() {
            return Ok(false);
        }
        let entry = zip.by_index_raw(index)?;
        if !entry.name().ends_with(".xml") || !wanted(entry.name()) {
            continue;
        }
        let size = entry.size();
        ensure!(
            size <= remaining.min(8 << 20) && !entry.is_symlink(),
            "Invalid document part"
        );
        drop(entry);
        xml.clear();
        zip.by_index(index)?.take(size + 1).read_to_end(&mut xml)?;
        ensure!(xml.len() as u64 == size, "Incorrect document size");
        remaining -= size;
        if text(&xml, cancelled)?.to_lowercase().contains(phrase) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[allow(non_upper_case_globals)]
fn text(xml: &[u8], cancelled: &impl Fn() -> bool) -> Result<String> {
    let mut out = String::new();
    // SAFETY: XmlLite takes a reference to a bounded memory stream. Borrowed names and
    // values are copied before advancing. No DTDs, external resources or document objects.
    unsafe {
        let stream = SHCreateMemStream(Some(xml)).context("No document stream")?;
        let mut raw = std::ptr::null_mut();
        CreateXmlReader(&IXmlReader::IID, &mut raw, None)?;
        let reader = IXmlReader::from_raw(raw);
        reader.SetProperty(
            XmlReaderProperty_DtdProcessing.0 as u32,
            Some(DtdProcessing_Prohibit.0 as isize),
        )?;
        reader.SetProperty(XmlReaderProperty_MaxElementDepth.0 as u32, Some(128))?;
        reader.SetInput(&stream)?;
        let mut node = XmlNodeType::default();
        let mut reading = 0usize;
        while !cancelled() {
            let status = reader.Read(Some(&mut node));
            if status == S_FALSE {
                break;
            }
            status.ok()?;
            let mut value = PCWSTR::null();
            match node {
                XmlNodeType_Element | XmlNodeType_EndElement => {
                    reader.GetLocalName(&mut value, None)?;
                    let name = value.to_string()?;
                    let start = node == XmlNodeType_Element;
                    if matches!(name.as_str(), "p" | "h" | "t" | "v") {
                        if !start {
                            reading = reading.saturating_sub(1);
                        } else if !reader.IsEmptyElement().as_bool() {
                            reading += 1;
                        }
                    }
                    if (!start && matches!(name.as_str(), "p" | "h" | "si" | "c"))
                        || (start && matches!(name.as_str(), "tab" | "br" | "s" | "line-break"))
                    {
                        out.push(' ');
                    }
                }
                XmlNodeType_Text | XmlNodeType_CDATA | XmlNodeType_Whitespace if reading != 0 => {
                    reader.GetValue(&mut value, None)?;
                    out.push_str(&value.to_string()?);
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn searches_document_parts_across_runs_but_not_attributes_or_unrelated_xml() -> Result<()> {
        for (ext, part, data) in [
            (
                "docx",
                "word/document.xml",
                "<p><t>A &amp; </t><t>B</t></p>",
            ),
            ("xlsx", "xl/sharedStrings.xml", "<si><t>A &amp; B</t></si>"),
            (
                "xlsx",
                "xl/worksheets/sheet1.xml",
                "<c><is><t>A &amp; B</t></is></c>",
            ),
            ("pptx", "ppt/slides/slide1.xml", "<p><t>A &amp; B</t></p>"),
            ("odt", "content.xml", "<p>A <span>&amp;</span> B</p>"),
        ] {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(part, SimpleFileOptions::default())?;
            write!(zip, "<root id='private'>{data}</root>")?;
            zip.start_file("other.xml", SimpleFileOptions::default())?;
            zip.write_all(b"<p>private</p>")?;
            let bytes = zip.finish()?.into_inner();
            let file = Path::new("example").with_extension(ext);
            assert!(contains(&file, &bytes, "a & b", &|| false).unwrap()?);
            assert!(!contains(&file, &bytes, "private", &|| false).unwrap()?);
        }
        assert!(text(b"<!DOCTYPE p [<!ENTITY a 'x'>]><p>&a;</p>", &|| false).is_err());
        Ok(())
    }
}
