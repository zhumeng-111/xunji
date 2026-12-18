use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use calamine::{Data, Reader, open_workbook_auto_from_rs};
use zip::ZipArchive;

use crate::models::ExtractedPage;

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "pdf", "docx", "xlsx", "xls", "xlsm", "xlsb", "ods", "pptx", "txt", "md", "csv", "json",
    "log", "html", "htm", "jpg", "jpeg", "png", "bmp", "webp", "gif", "tif", "tiff",
];

const MAX_TEXT_CHARS: usize = 1_500_000;
const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

pub fn supported_extensions() -> Vec<&'static str> {
    SUPPORTED_EXTENSIONS.to_vec()
}

pub fn max_file_bytes() -> u64 {
    MAX_FILE_BYTES
}

pub fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .trim_start_matches('.')
        .to_ascii_lowercase()
}

pub fn is_supported(ext: &str) -> bool {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    SUPPORTED_EXTENSIONS.iter().any(|item| *item == ext)
}

pub fn extract_document(path: &Path, ext: &str) -> Result<Vec<ExtractedPage>> {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let pages = match ext.as_str() {
        "pdf" => extract_pdf(path)?,
        "docx" => extract_docx(path)?,
        "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" => extract_spreadsheet(path)?,
        "pptx" => extract_pptx(path)?,
        "txt" | "md" | "csv" | "json" | "log" => vec![ExtractedPage {
            page: None,
            text: read_text_file(path)?,
        }],
        "html" | "htm" => vec![ExtractedPage {
            page: None,
            text: strip_html(&read_text_file(path)?),
        }],
        "jpg" | "jpeg" | "png" | "bmp" | "webp" | "gif" | "tif" | "tiff" => vec![ExtractedPage {
            page: None,
            text: crate::ocr::recognize_image_file(path)?,
        }],
        other => anyhow::bail!("不支持的文件类型：.{other}"),
    };
    Ok(cap_pages(pages))
}

pub fn extract_text(path: &Path) -> Result<String> {
    let ext = extension_of(path);
    let pages = extract_document(path, &ext)?;
    Ok(pages
        .into_iter()
        .map(|page| page.text)
        .collect::<Vec<_>>()
        .join("\n\n"))
}

fn cap_pages(pages: Vec<ExtractedPage>) -> Vec<ExtractedPage> {
    let mut remaining = MAX_TEXT_CHARS;
    let mut out = Vec::with_capacity(pages.len());

    for mut page in pages {
        if remaining == 0 {
            break;
        }
        let count = page.text.chars().count();
        if count > remaining {
            page.text = page.text.chars().take(remaining).collect();
        }
        remaining = remaining.saturating_sub(page.text.chars().count());
        if !page.text.trim().is_empty() {
            out.push(page);
        }
    }
    out
}

fn read_text_file(path: &Path) -> Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("读取文件失败：{}", path.display()))?;
    if bytes.is_empty() {
        return Ok(String::new());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(&bytes);
        return Ok(text.into_owned());
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (text, _, _) = encoding_rs::UTF_16BE.decode(&bytes);
        return Ok(text.into_owned());
    }
    match std::str::from_utf8(&bytes) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => {
            let (text, _, _) = encoding_rs::GB18030.decode(&bytes);
            Ok(text.into_owned())
        }
    }
}

fn extract_pdf(path: &Path) -> Result<Vec<ExtractedPage>> {
    let pages = pdf_extract::extract_text_by_pages(path)
        .map_err(|error| anyhow!("PDF 解析失败：{error}"))?;
    let mut pages: Vec<ExtractedPage> = pages
        .into_iter()
        .enumerate()
        .map(|(index, text)| ExtractedPage {
            page: Some((index + 1) as u32),
            text,
        })
        .collect();

    let empty_indices: Vec<usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(index, page)| page.text.trim().is_empty().then_some(index))
        .collect();
    if empty_indices.is_empty() {
        return Ok(pages);
    }

    let has_text_layer = pages.iter().any(|page| !page.text.trim().is_empty());
    match crate::ocr::ocr_pdf_pages(path, &empty_indices) {
        Ok(texts) => {
            for (index, text) in empty_indices.into_iter().zip(texts) {
                pages[index].text = text;
            }
        }
        Err(error) => {
            if !has_text_layer {
                return Err(error).with_context(|| {
                    format!(
                        "扫描版 PDF 没有可提取的文本层，OCR 也失败：{}",
                        path.display()
                    )
                });
            }
        }
    }

    Ok(pages)
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>> {
    let file =
        File::open(path).with_context(|| format!("打开 Office 文件失败：{}", path.display()))?;
    ZipArchive::new(file).with_context(|| format!("解析 Office 文件失败：{}", path.display()))
}

fn read_zip_entry(archive: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut file = archive
        .by_name(name)
        .with_context(|| format!("Office 文件缺少条目：{name}"))?;
    let mut xml = String::new();
    file.read_to_string(&mut xml)
        .with_context(|| format!("读取 Office 条目失败：{name}"))?;
    Ok(xml)
}

fn extract_docx(path: &Path) -> Result<Vec<ExtractedPage>> {
    let mut archive = open_zip(path)?;
    let xml = read_zip_entry(&mut archive, "word/document.xml")?;
    let text = extract_run_text(&xml, "w:t", "w:p");
    Ok(vec![ExtractedPage { page: None, text }])
}

fn extract_pptx(path: &Path) -> Result<Vec<ExtractedPage>> {
    let mut archive = open_zip(path)?;
    let mut slides: Vec<(usize, String)> = Vec::new();

    for index in 0..archive.len() {
        let name = {
            let file = archive
                .by_index(index)
                .with_context(|| format!("读取 PPTX 条目失败：{index}"))?;
            file.name()
                .map_err(|error| anyhow!("读取 PPTX 条目名称失败：{error}"))?
                .to_string()
        };
        if let Some(number) = slide_number(&name) {
            slides.push((number, name));
        }
    }

    slides.sort_by_key(|(number, _)| *number);
    let mut text = String::new();
    for (number, name) in slides {
        let xml = read_zip_entry(&mut archive, &name)?;
        text.push_str(&format!("幻灯片 {number}\n"));
        text.push_str(&extract_run_text(&xml, "a:t", "a:p"));
        text.push('\n');
    }

    Ok(vec![ExtractedPage { page: None, text }])
}

fn slide_number(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("ppt/slides/slide")?;
    let number = rest.strip_suffix(".xml")?;
    number.parse().ok()
}

fn extract_spreadsheet(path: &Path) -> Result<Vec<ExtractedPage>> {
    let bytes =
        std::fs::read(path).with_context(|| format!("读取 Excel 文件失败：{}", path.display()))?;
    // 按文件内容识别格式：有些 .xlsx 实际是老版 .xls（OLE/BIFF），只看扩展名会解析失败。
    let mut workbook = open_workbook_auto_from_rs(Cursor::new(bytes)).with_context(|| {
        format!(
            "解析 Excel 文件失败（可能是加密、损坏或不受支持的格式）：{}",
            path.display()
        )
    })?;

    let mut text = String::new();
    for (sheet_name, range) in workbook.worksheets() {
        let mut sheet_text = String::new();
        for row in range.rows() {
            let mut cells: Vec<String> = Vec::new();
            for cell in row {
                if matches!(cell, Data::Empty) {
                    continue;
                }
                let value = match cell {
                    Data::DateTime(datetime) => datetime
                        .as_datetime()
                        .map(|value| {
                            if value.time() == chrono::NaiveTime::MIN {
                                value.date().to_string()
                            } else {
                                value.format("%Y-%m-%d %H:%M:%S").to_string()
                            }
                        })
                        .unwrap_or_else(|| cell.to_string()),
                    _ => cell.to_string(),
                };
                if !value.is_empty() {
                    cells.push(value);
                }
            }
            if !cells.is_empty() {
                sheet_text.push_str(&cells.join("\t"));
                sheet_text.push('\n');
            }
        }
        if !sheet_text.trim().is_empty() {
            text.push_str("工作表：");
            text.push_str(&sheet_name);
            text.push('\n');
            text.push_str(&sheet_text);
            text.push('\n');
        }
    }

    Ok(vec![ExtractedPage { page: None, text }])
}

fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
            out.push(' ');
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    decode_xml_entities(&out)
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        if let Some(semicolon) = after.find(';') {
            let entity = &after[1..semicolon];
            let decoded = match entity {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" => Some("'".to_string()),
                "nbsp" => Some(" ".to_string()),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(|ch| ch.to_string())
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|ch| ch.to_string()),
                _ => None,
            };

            if let Some(decoded) = decoded {
                out.push_str(&decoded);
                rest = &after[semicolon + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &after[1..];
    }

    out.push_str(rest);
    out
}

fn extract_run_text(xml: &str, text_tag: &str, paragraph_tag: &str) -> String {
    let mut out = String::new();
    let mut index = 0usize;

    while index < xml.len() {
        let Some(relative) = xml[index..].find('<') else {
            break;
        };
        let start = index + relative;

        if xml[start..].starts_with("</") {
            let name_end = xml[start + 2..]
                .find('>')
                .map(|position| start + 2 + position)
                .unwrap_or(xml.len());
            let name = xml[start + 2..name_end].trim();
            if name == paragraph_tag {
                out.push('\n');
            }
            index = (name_end + 1).min(xml.len());
            continue;
        }

        let rest = &xml[start + 1..];
        let name_len = rest
            .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        let Some(gt_relative) = rest.find('>') else {
            break;
        };
        let gt = start + 1 + gt_relative;
        let next = gt + 1;
        let self_closing = gt > start && xml.as_bytes()[gt - 1] == b'/';

        if name == text_tag {
            if self_closing {
                index = next;
                continue;
            }
            let close_pattern = format!("</{text_tag}>");
            if let Some(close_relative) = xml[next..].find(&close_pattern) {
                let content_end = next + close_relative;
                out.push_str(&decode_xml_entities(&xml[next..content_end]));
                index = content_end + close_pattern.len();
            } else {
                index = next;
            }
            continue;
        }

        if matches!(name, "w:tab" | "a:tab") {
            out.push('\t');
        } else if matches!(name, "w:br" | "w:cr" | "a:br") {
            out.push('\n');
        }
        index = next;
    }

    out
}
