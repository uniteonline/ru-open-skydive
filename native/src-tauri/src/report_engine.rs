//! Native Pure-Rust Executive Report Engine (`.xlsx` with live Excel `=SUM()` formulas + Interactive HTML Dashboard).
//! Zero external Excel dependency — works on EVERY Windows PC and opens cleanly in Excel, LibreOffice, WPS, and browsers!

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn deserialize_flexible_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(val_as_display(&val))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportMetric {
    pub label: String,
    #[serde(deserialize_with = "deserialize_flexible_string")]
    pub value: String,
    #[serde(default)]
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    pub summary_metrics: Vec<ReportMetric>,
    #[serde(default = "default_true")]
    pub add_totals_row: bool,
    #[serde(default = "default_true")]
    pub open_after: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnTotalKind {
    Sum,
    Average,
    Skip,
}

/// First-Principles Column Aggregation Classifier:
/// Never sum unit prices, FX rates, ratios (LTV/CAC, ROI), churn rates, tariffs,
/// or Russian accounting identifiers (ИНН, КПП, ОГРН, БИК, номера, годы, артикулы, сроки)!
fn classify_column_total(header: &str) -> ColumnTotalKind {
    let l = header.to_lowercase().replace('ё', "е");
    if l.contains("курс")
        || l.contains("цена")
        || l.contains("тариф")
        || l.contains("ставк")
        || l.contains("ltv")
        || l.contains("cac")
        || l.contains("roi")
        || l.contains("коэф")
        || l.contains("марж")
        || l.contains("отток")
        || l.contains("churn")
        || l.contains("price")
        || l.contains("rate")
        || l.contains("ratio")
        || l.contains("инн")
        || l.contains("кпп")
        || l.contains("огрн")
        || l.contains("бик")
        || l.contains("снилс")
        || l.contains("номер")
        || l.contains('№')
        || l == "id"
        || l.starts_with("id ")
        || l.ends_with(" id")
        || l.contains("год")
        || l.contains("артикул")
        || l.contains("код")
        || l.contains("телефон")
        || l.contains("индекс")
        || l.contains("срок")
        || l.contains("дней")
        || l.contains("месяц")
    {
        return ColumnTotalKind::Skip;
    }
    if l.contains("средн") || l.contains("чек") || l.contains("доля") || l.contains('%') || l.contains("процент") {
        return ColumnTotalKind::Average;
    }
    ColumnTotalKind::Sum
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocSection {
    #[serde(default)]
    pub heading: String,
    #[serde(default)]
    pub paragraphs: Vec<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub table_columns: Vec<String>,
    #[serde(default)]
    pub table_rows: Vec<Vec<serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub sections: Vec<DocSection>,
    #[serde(default = "default_true")]
    pub open_after: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneratedDocument {
    pub docx_path: String,
    pub html_path: String,
    pub sections_count: usize,
    pub summary_ru: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneratedReport {
    pub xlsx_path: String,
    pub html_path: String,
    pub rows_count: usize,
    pub cols_count: usize,
    pub summary_ru: String,
}

fn reports_dir() -> PathBuf {
    let base = dirs::desktop_dir()
        .or_else(dirs::document_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Отчёты Skydive");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn sanitize_filename(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars().take(42) {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "report".to_string()
    } else {
        trimmed.to_string()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn html_escape(s: &str) -> String {
    xml_escape(s)
}

fn col_letter(idx0: usize) -> String {
    let mut n = idx0 + 1;
    let mut s = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

fn val_as_f64(v: &serde_json::Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    if let Some(s) = v.as_str() {
        let cleaned = s
            .replace(' ', "")
            .replace('\u{a0}', "")
            .replace(['−', '–'], "-")
            .replace(',', ".")
            .trim_start_matches(['~', '≈', '+'])
            .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.')
            .to_string();
        if !cleaned.is_empty() {
            return cleaned.parse::<f64>().ok();
        }
    }
    None
}

fn val_as_display(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => if *b { "Да" } else { "Нет" }.into(),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                format_ru_int(i)
            } else if let Some(f) = n.as_f64() {
                format_ru_float(f)
            } else {
                n.to_string()
            }
        }
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn format_ru_int(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    let rev: String = out.chars().rev().collect();
    if neg { format!("-{rev}") } else { rev }
}

fn format_ru_float(f: f64) -> String {
    if (f.fract()).abs() < 1e-6 {
        format_ru_int(f.round() as i64)
    } else {
        let rounded = (f * 100.0).round() / 100.0;
        let whole = rounded.trunc() as i64;
        let frac = ((rounded.fract().abs()) * 100.0).round() as u64;
        format!("{},{:02}", format_ru_int(whole), frac % 100)
    }
}

/// Minimal pure-Rust CRC32 + STORE ZIP writer for 100% standards-compliant `.xlsx` OOXML files.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

pub fn build_zip_store(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let len = data.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() as u16;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // method 0 = STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x599B_u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x599B_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn build_xlsx_bytes(spec: &ReportSpec) -> Vec<u8> {
    let cols_count = spec.columns.len().max(1);
    let mut sheet = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<cols>"#,
    );
    for c in 0..cols_count {
        let idx = c + 1;
        let width = if c == 0 { 26 } else { 18 };
        sheet.push_str(&format!(r#"<col min="{idx}" max="{idx}" width="{width}" customWidth="1"/>"#));
    }
    sheet.push_str("</cols><sheetData>");

    // Row 1: Styled Header
    sheet.push_str(r#"<row r="1" ht="24" customHeight="1">"#);
    for (c, col_name) in spec.columns.iter().enumerate() {
        let r = format!("{}1", col_letter(c));
        sheet.push_str(&format!(
            r#"<c r="{r}" s="1" t="inlineStr"><is><t>{}</t></is></c>"#,
            xml_escape(col_name)
        ));
    }
    sheet.push_str("</row>");

    // Detect numeric columns so we add real live Excel =SUM(...) formulas in Totals row!
    let mut numeric_col_counts = vec![0usize; cols_count];
    for (ri, row) in spec.rows.iter().enumerate() {
        let row_num = ri + 2;
        sheet.push_str(&format!(r#"<row r="{row_num}">"#));
        for c in 0..cols_count {
            let cell_ref = format!("{}{}", col_letter(c), row_num);
            let val = row.get(c).unwrap_or(&serde_json::Value::Null);
            if let Some(s) = val.as_str() {
                if let Some(formula) = s.strip_prefix('=') {
                    sheet.push_str(&format!(r#"<c r="{cell_ref}"><f>{}</f></c>"#, xml_escape(formula)));
                    continue;
                }
            }
            if let Some(num) = val_as_f64(val) {
                if c > 0 {
                    numeric_col_counts[c] += 1;
                }
                sheet.push_str(&format!(r#"<c r="{cell_ref}"><v>{num}</v></c>"#));
            } else {
                let txt = val_as_display(val);
                sheet.push_str(&format!(
                    r#"<c r="{cell_ref}" t="inlineStr"><is><t>{}</t></is></c>"#,
                    xml_escape(&txt)
                ));
            }
        }
        sheet.push_str("</row>");
    }

    if spec.add_totals_row && !spec.rows.is_empty() {
        let tot_row = spec.rows.len() + 2;
        let last_data = spec.rows.len() + 1;
        sheet.push_str(&format!(r#"<row r="{tot_row}">"#));
        sheet.push_str(&format!(
            r#"<c r="A{tot_row}" s="2" t="inlineStr"><is><t>Итого</t></is></c>"#
        ));
        for c in 1..cols_count {
            if numeric_col_counts[c] > 0 {
                let col = col_letter(c);
                let kind = spec
                    .columns
                    .get(c)
                    .map(|h| classify_column_total(h))
                    .unwrap_or(ColumnTotalKind::Sum);
                match kind {
                    ColumnTotalKind::Skip => {
                        sheet.push_str(&format!(
                            r#"<c r="{col}{tot_row}" s="2" t="inlineStr"><is><t>—</t></is></c>"#
                        ));
                    }
                    ColumnTotalKind::Average => {
                        let f = format!("AVERAGE({col}2:{col}{last_data})");
                        sheet.push_str(&format!(r#"<c r="{col}{tot_row}" s="2"><f>{f}</f></c>"#));
                    }
                    ColumnTotalKind::Sum => {
                        let f = format!("SUM({col}2:{col}{last_data})");
                        sheet.push_str(&format!(r#"<c r="{col}{tot_row}" s="2"><f>{f}</f></c>"#));
                    }
                }
            }
        }
        sheet.push_str("</row>");
    }

    sheet.push_str("</sheetData></worksheet>");

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let wb = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Отчёт Skydive" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;

    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="3">
    <font><sz val="11"/><name val="Segoe UI"/></font>
    <font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Segoe UI"/></font>
    <font><b/><sz val="11"/><color rgb="FF0B1409"/><name val="Segoe UI"/></font>
  </fonts>
  <fills count="4">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF18241C"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE4F9B8"/></patternFill></fill>
  </fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="3">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/>
    <xf numFmtId="0" fontId="2" fillId="3" borderId="0" xfId="0" applyFont="1" applyFill="1"/>
  </cellXfs>
</styleSheet>"#;

    build_zip_store(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", wb.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

fn build_html_dashboard(spec: &ReportSpec, xlsx_name: &str) -> String {
    let cols_count = spec.columns.len().max(1);
    let mut col_sums = vec![0.0f64; cols_count];
    let mut col_nums = vec![0usize; cols_count];
    let mut chart_bars: Vec<(String, f64)> = Vec::new();

    for row in &spec.rows {
        let label = row.first().map(val_as_display).unwrap_or_default();
        for c in 1..cols_count {
            if let Some(v) = row.get(c).and_then(val_as_f64) {
                col_sums[c] += v;
                col_nums[c] += 1;
                if c == 1 && !label.is_empty() {
                    chart_bars.push((label.clone(), v));
                }
            }
        }
    }

    let mut metrics = spec.summary_metrics.clone();
    if metrics.is_empty() {
        metrics.push(ReportMetric {
            label: "Строк в отчёте".into(),
            value: spec.rows.len().to_string(),
            hint: "Автоматическая сводка".into(),
        });
        for c in 1..cols_count.min(5) {
            if col_nums[c] > 0 {
                let hdr = spec.columns.get(c).cloned().unwrap_or_default();
                match classify_column_total(&hdr) {
                    ColumnTotalKind::Skip => continue,
                    ColumnTotalKind::Average => {
                        metrics.push(ReportMetric {
                            label: hdr,
                            value: format_ru_float(col_sums[c] / col_nums[c] as f64),
                            hint: "Среднее".into(),
                        });
                    }
                    ColumnTotalKind::Sum => {
                        metrics.push(ReportMetric {
                            label: hdr,
                            value: format_ru_float(col_sums[c]),
                            hint: "Сумма".into(),
                        });
                    }
                }
                if metrics.len() >= 4 {
                    break;
                }
            }
        }
    }

    let kpi_html: String = metrics
        .iter()
        .take(4)
        .map(|m| {
            format!(
                r#"<div class="kpi"><div class="kpi-label">{}</div><div class="kpi-val">{}</div><div class="kpi-hint">{}</div></div>"#,
                html_escape(&m.label),
                html_escape(&m.value),
                html_escape(&m.hint)
            )
        })
        .collect();

    let max_bar = chart_bars.iter().map(|(_, v)| *v).fold(0.0f64, f64::max).max(1.0);
    let chart_html = if !chart_bars.is_empty() {
        let bars: String = chart_bars
            .iter()
            .take(10)
            .map(|(lbl, val)| {
                let pct = ((*val / max_bar) * 100.0).clamp(4.0, 100.0);
                format!(
                    r#"<div class="bar-row"><div class="bar-lbl">{}</div><div class="bar-track"><div class="bar-fill" style="width:{pct:.1}%"></div></div><div class="bar-num">{}</div></div>"#,
                    html_escape(lbl),
                    html_escape(&format_ru_float(*val))
                )
            })
            .collect();
        format!(
            r#"<section class="card"><h2>Визуализация · {}</h2><div class="chart">{bars}</div></section>"#,
            html_escape(spec.columns.get(1).map(|s| s.as_str()).unwrap_or("Показатель"))
        )
    } else {
        String::new()
    };

    let head_cells: String = spec
        .columns
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            let cls = if idx > 0 && col_nums.get(idx).copied().unwrap_or(0) > 0 {
                r#" class="num""#
            } else {
                ""
            };
            format!("<th{cls}>{}</th>", html_escape(c))
        })
        .collect();

    let mut body_rows = String::new();
    for row in &spec.rows {
        body_rows.push_str("<tr>");
        for c in 0..cols_count {
            let txt = row.get(c).map(val_as_display).unwrap_or_default();
            let cls = if c > 0 && row.get(c).and_then(val_as_f64).is_some() {
                r#" class="num""#
            } else {
                ""
            };
            body_rows.push_str(&format!("<td{cls}>{}</td>", html_escape(&txt)));
        }
        body_rows.push_str("</tr>");
    }

    if spec.add_totals_row && !spec.rows.is_empty() {
        body_rows.push_str(r#"<tr class="totals"><td>Итого</td>"#);
        for c in 1..cols_count {
            if col_nums[c] > 0 {
                let kind = spec
                    .columns
                    .get(c)
                    .map(|h| classify_column_total(h))
                    .unwrap_or(ColumnTotalKind::Sum);
                match kind {
                    ColumnTotalKind::Skip => {
                        body_rows.push_str(r#"<td class="num">—</td>"#);
                    }
                    ColumnTotalKind::Average => {
                        let val = col_sums[c] / col_nums[c] as f64;
                        body_rows.push_str(&format!(r#"<td class="num">{}</td>"#, html_escape(&format_ru_float(val))));
                    }
                    ColumnTotalKind::Sum => {
                        body_rows.push_str(&format!(r#"<td class="num">{}</td>"#, html_escape(&format_ru_float(col_sums[c]))));
                    }
                }
            } else {
                body_rows.push_str("<td></td>");
            }
        }
        body_rows.push_str("</tr>");
    }

    format!(
        r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{title} · ru-skydive</title>
<style>
  :root {{ --bg:#101215; --card:#16191e; --border:rgba(255,255,255,.09); --text:#eef1f5; --sub:#8d96a5; --accent:#34d399; --accent-soft:rgba(52,211,153,.10); }}
  * {{ box-sizing:border-box; margin:0; padding:0; }}
  body {{ background:var(--bg); color:var(--text); font:14px/1.5 "Segoe UI Variable Text","Segoe UI",system-ui,sans-serif; padding:28px; }}
  .wrap {{ max-width:960px; margin:0 auto; display:flex; flex-direction:column; gap:18px; }}
  header {{ display:flex; justify-content:space-between; align-items:flex-end; gap:16px; flex-wrap:wrap; padding-bottom:14px; border-bottom:1px solid var(--border); }}
  .badge {{ display:inline-block; padding:3px 9px; border-radius:6px; background:rgba(255,255,255,.05); border:1px solid var(--border); color:var(--sub); font-size:11.5px; font-weight:500; margin-bottom:8px; }}
  h1 {{ font-size:24px; font-weight:600; letter-spacing:-.02em; }}
  .sub {{ color:var(--sub); margin-top:4px; font-size:13.5px; }}
  .actions {{ display:flex; gap:8px; }}
  button, a.btn {{ padding:8px 14px; border-radius:8px; border:1px solid var(--border); background:#1c2026; color:var(--text); font-weight:500; font-size:13px; cursor:pointer; text-decoration:none; }}
  button.primary {{ background:#eef1f5; color:#101215; border-color:transparent; font-weight:600; }}
  .kpis {{ display:grid; grid-template-columns:repeat(auto-fit,minmax(190px,1fr)); gap:12px; }}
  .kpi {{ background:var(--card); border:1px solid var(--border); border-radius:12px; padding:16px; }}
  .kpi-label {{ font-size:12px; color:var(--sub); }}
  .kpi-val {{ font-size:22px; font-weight:600; color:var(--text); margin:4px 0; font-variant-numeric:tabular-nums; }}
  .kpi-hint {{ font-size:11.5px; color:var(--sub); }}
  .card {{ background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px 20px; }}
  .card h2 {{ font-size:14px; font-weight:600; margin-bottom:14px; color:#d1d7e0; }}
  .chart {{ display:flex; flex-direction:column; gap:10px; }}
  .bar-row {{ display:grid; grid-template-columns:160px 1fr 120px; gap:12px; align-items:center; }}
  .bar-lbl {{ font-size:13px; color:#d7dce3; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }}
  .bar-track {{ height:8px; background:rgba(255,255,255,.06); border-radius:999px; overflow:hidden; }}
  .bar-fill {{ height:100%; background:var(--accent); border-radius:999px; }}
  .bar-num {{ text-align:right; font-weight:600; font-variant-numeric:tabular-nums; color:var(--text); }}
  table {{ width:100%; border-collapse:collapse; }}
  th, td {{ text-align:left; padding:10px 12px; border-bottom:1px solid rgba(255,255,255,.07); }}
  th {{ font-size:11.5px; color:var(--sub); font-weight:600; text-transform:uppercase; letter-spacing:.03em; }}
  th.num, td.num {{ text-align:right; font-variant-numeric:tabular-nums; }}
  tr.totals td {{ font-weight:600; color:var(--accent); background:var(--accent-soft); border-top:1px solid rgba(52,211,153,.28); }}
  @media print {{ body {{ background:#fff; color:#111; }} .card,.kpi {{ background:#fff; border-color:#ddd; }} .kpi-val,tr.totals td,.bar-num {{ color:#111; }} .actions {{ display:none; }} }}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div>
      <div class="badge">ru-skydive · Excel + HTML</div>
      <h1>{title}</h1>
      <div class="sub">{subtitle}</div>
    </div>
    <div class="actions">
      <a class="btn" href="{xlsx_link}" download>Открыть Excel (.xlsx)</a>
      <button class="primary" onclick="window.print()">Печать / PDF</button>
    </div>
  </header>
  <section class="kpis">{kpi_html}</section>
  {chart_html}
  <section class="card">
    <h2>Детальная таблица</h2>
    <table><thead><tr>{head_cells}</tr></thead><tbody>{body_rows}</tbody></table>
  </section>
</div>
</body>
</html>"#,
        title = html_escape(&spec.title),
        subtitle = html_escape(&spec.subtitle),
        xlsx_link = html_escape(xlsx_name),
        kpi_html = kpi_html,
        chart_html = chart_html,
        head_cells = head_cells,
        body_rows = body_rows,
    )
}

fn has_installed_word_processor() -> bool {
    for p in [
        r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE",
        r"C:\Program Files (x86)\Microsoft Office\root\Office16\WINWORD.EXE",
        r"C:\Program Files\LibreOffice\program\soffice.exe",
    ] {
        if std::path::Path::new(p).is_file() {
            return true;
        }
    }
    false
}

/// Pure-Rust Standards-Compliant OOXML `.docx` Generator (zero external MS Word dependency!).
/// Produces styled Russian headings, paragraphs, bullet lists, and formatted tables opening cleanly
/// in MS Word, LibreOffice, WPS, and Google Docs!
fn build_docx_bytes(spec: &DocumentSpec) -> Vec<u8> {
    let mut body = String::with_capacity(4096);
    // Title
    body.push_str(&format!(
        r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="36"/><w:color w:val="16241B"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        xml_escape(&spec.title)
    ));
    if !spec.subtitle.trim().is_empty() {
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:after="240"/></w:pPr><w:r><w:rPr><w:i/><w:sz w:val="22"/><w:color w:val="55685D"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
            xml_escape(&spec.subtitle)
        ));
    }

    for sec in &spec.sections {
        if !sec.heading.trim().is_empty() {
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:spacing w:before="240" w:after="100"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="28"/><w:color w:val="1B4332"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                xml_escape(&sec.heading)
            ));
        }
        for p in &sec.paragraphs {
            if !p.trim().is_empty() {
                body.push_str(&format!(
                    r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                    xml_escape(p)
                ));
            }
        }
        for b in &sec.bullets {
            if !b.trim().is_empty() {
                body.push_str(&format!(
                    r#"<w:p><w:pPr><w:ind w:left="360"/><w:spacing w:after="80"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t xml:space="preserve">• {}</w:t></w:r></w:p>"#,
                    xml_escape(b)
                ));
            }
        }
        if !sec.table_columns.is_empty() {
            body.push_str(r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="6" w:color="CBD5CE"/><w:bottom w:val="single" w:sz="6" w:color="CBD5CE"/><w:left w:val="single" w:sz="4" w:color="CBD5CE"/><w:right w:val="single" w:sz="4" w:color="CBD5CE"/><w:insideH w:val="single" w:sz="4" w:color="E2E8E4"/><w:insideV w:val="single" w:sz="4" w:color="E2E8E4"/></w:tblBorders></w:tblPr>"#);
            // Header row
            body.push_str("<w:tr>");
            for col in &sec.table_columns {
                body.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:shd w:val="clear" w:fill="18241C"/></w:tcPr><w:p><w:r><w:rPr><w:b/><w:sz w:val="20"/><w:color w:val="FFFFFF"/></w:rPr><w:t>{}</w:t></w:r></w:p></w:tc>"#,
                    xml_escape(col)
                ));
            }
            body.push_str("</w:tr>");
            for row in &sec.table_rows {
                body.push_str("<w:tr>");
                for c in 0..sec.table_columns.len() {
                    let txt = row.get(c).map(val_as_display).unwrap_or_default();
                    body.push_str(&format!(
                        r#"<w:tc><w:p><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>{}</w:t></w:r></w:p></w:tc>"#,
                        xml_escape(&txt)
                    ));
                }
                body.push_str("</w:tr>");
            }
            body.push_str("</w:tbl><w:p/>");
        }
    }

    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1417"/></w:sectPr></w:body>
</w:document>"#
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    build_zip_store(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("word/document.xml", document_xml.as_bytes()),
    ])
}

fn build_document_html_preview(spec: &DocumentSpec, docx_name: &str) -> String {
    let mut sections_html = String::new();
    for sec in &spec.sections {
        sections_html.push_str("<section class=\"doc-sec\">");
        if !sec.heading.trim().is_empty() {
            sections_html.push_str(&format!("<h2>{}</h2>", html_escape(&sec.heading)));
        }
        for p in &sec.paragraphs {
            if !p.trim().is_empty() {
                sections_html.push_str(&format!("<p>{}</p>", html_escape(p)));
            }
        }
        if !sec.bullets.is_empty() {
            sections_html.push_str("<ul>");
            for b in &sec.bullets {
                if !b.trim().is_empty() {
                    sections_html.push_str(&format!("<li>{}</li>", html_escape(b)));
                }
            }
            sections_html.push_str("</ul>");
        }
        if !sec.table_columns.is_empty() {
            sections_html.push_str("<table><thead><tr>");
            for col in &sec.table_columns {
                sections_html.push_str(&format!("<th>{}</th>", html_escape(col)));
            }
            sections_html.push_str("</tr></thead><tbody>");
            for row in &sec.table_rows {
                sections_html.push_str("<tr>");
                for c in 0..sec.table_columns.len() {
                    let txt = row.get(c).map(val_as_display).unwrap_or_default();
                    sections_html.push_str(&format!("<td>{}</td>", html_escape(&txt)));
                }
                sections_html.push_str("</tr>");
            }
            sections_html.push_str("</tbody></table>");
        }
        sections_html.push_str("</section>");
    }

    format!(
        r#"<!doctype html>
<html lang="ru"><head><meta charset="utf-8" /><title>{title} · ru-skydive Word (.docx)</title>
<style>
  body {{ background:#101215; color:#18201b; font:15px/1.62 "Segoe UI",system-ui,sans-serif; padding:28px 18px; margin:0; }}
  .bar {{ max-width:820px; margin:0 auto 14px; display:flex; justify-content:space-between; align-items:center; gap:10px; }}
  .badge {{ padding:4px 10px; border-radius:6px; background:rgba(255,255,255,.06); border:1px solid rgba(255,255,255,.10); color:#9ca3af; font-size:12px; font-weight:500; }}
  .acts {{ display:flex; gap:8px; }}
  a.btn, button {{ padding:8px 14px; border-radius:8px; border:1px solid rgba(255,255,255,.12); background:#1c2026; color:#eef1f5; font-weight:500; font-size:13px; text-decoration:none; cursor:pointer; }}
  button.primary {{ background:#eef1f5; color:#101215; border:none; font-weight:600; }}
  .page {{ max-width:820px; margin:0 auto; background:#fff; border-radius:10px; padding:44px 52px; box-shadow:0 18px 50px rgba(0,0,0,.45); }}
  h1 {{ font-size:25px; color:#111827; margin:0 0 6px; }}
  .sub {{ color:#4b5563; margin-bottom:24px; }}
  .doc-sec {{ margin-bottom:22px; }}
  h2 {{ font-size:17px; color:#1f2937; border-bottom:1px solid #e5e7eb; padding-bottom:4px; margin:0 0 10px; }}
  p {{ margin:0 0 10px; }}
  ul {{ margin:0 0 12px 20px; padding:0; }}
  li {{ margin-bottom:5px; }}
  table {{ width:100%; border-collapse:collapse; margin-top:10px; font-size:14px; }}
  th {{ background:#1f2937; color:#fff; text-align:left; padding:9px 12px; }}
  td {{ border-bottom:1px solid #e5e7eb; padding:9px 12px; }}
  @media print {{ body {{ background:#fff; padding:0; }} .bar {{ display:none; }} .page {{ box-shadow:none; padding:24px; }} }}
</style></head>
<body>
  <div class="bar">
    <span class="badge">ru-skydive · Word (.docx) + A4 предпросмотр</span>
    <div class="acts">
      <a class="btn" href="{docx_link}" download>Открыть Word (.docx)</a>
      <button class="primary" onclick="window.print()">Печать / PDF</button>
    </div>
  </div>
  <article class="page">
    <h1>{title}</h1>
    <div class="sub">{subtitle}</div>
    {sections_html}
  </article>
</body></html>"#,
        title = html_escape(&spec.title),
        subtitle = html_escape(&spec.subtitle),
        docx_link = html_escape(docx_name),
        sections_html = sections_html,
    )
}

pub fn generate_word_document(spec: &DocumentSpec) -> Result<GeneratedDocument, String> {
    if spec.title.trim().is_empty() {
        return Err("Документ Word должен иметь заголовок.".into());
    }
    let dir = reports_dir();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stem = format!("{}_{}", sanitize_filename(&spec.title), ts % 100_000);
    let docx_name = format!("{stem}.docx");
    let html_name = format!("{stem}_doc.html");
    let docx_path = dir.join(&docx_name);
    let html_path = dir.join(&html_name);

    fs::write(&docx_path, build_docx_bytes(spec))
        .map_err(|e| format!("Не удалось сохранить Word-файл (.docx): {e}"))?;
    fs::write(&html_path, build_document_html_preview(spec, &docx_name))
        .map_err(|e| format!("Не удалось сохранить HTML-предпросмотр документа: {e}"))?;

    if spec.open_after {
        if has_installed_word_processor() {
            let _ = open::that(&docx_path);
        } else {
            let _ = open::that(&html_path);
        }
    }

    Ok(GeneratedDocument {
        docx_path: docx_path.display().to_string(),
        html_path: html_path.display().to_string(),
        sections_count: spec.sections.len(),
        summary_ru: format!(
            "📄 Документ Word «{}» готов ({} разд.)!\n• Word (.docx): {}\n• A4-предпросмотр / PDF: {}",
            spec.title,
            spec.sections.len(),
            docx_path.display(),
            html_path.display()
        ),
    })
}

pub fn generate_executive_report(spec: &ReportSpec) -> Result<GeneratedReport, String> {
    if spec.columns.is_empty() {
        return Err("Отчёт должен содержать хотя бы одну колонку.".into());
    }
    let dir = reports_dir();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stem = format!("{}_{}", sanitize_filename(&spec.title), ts % 100_000);
    let xlsx_name = format!("{stem}.xlsx");
    let html_name = format!("{stem}.html");
    let xlsx_path = dir.join(&xlsx_name);
    let html_path = dir.join(&html_name);

    let xlsx_bytes = build_xlsx_bytes(spec);
    fs::write(&xlsx_path, &xlsx_bytes)
        .map_err(|e| format!("Не удалось сохранить Excel-файл: {e}"))?;

    let html = build_html_dashboard(spec, &xlsx_name);
    fs::write(&html_path, html)
        .map_err(|e| format!("Не удалось сохранить HTML-отчёт: {e}"))?;

    if spec.open_after {
        // Open visual HTML dashboard immediately (works on EVERY Windows PC even without Excel installed!)
        let _ = open::that(&html_path);
    }

    Ok(GeneratedReport {
        xlsx_path: xlsx_path.display().to_string(),
        html_path: html_path.display().to_string(),
        rows_count: spec.rows.len(),
        cols_count: spec.columns.len(),
        summary_ru: format!(
            "📊 Отчёт «{}» готов ({} строк, {} колонок)!\n• Excel с формулами =SUM(): {}\n• Интерактивный дашборд: {}",
            spec.title,
            spec.rows.len(),
            spec.columns.len(),
            xlsx_path.display(),
            html_path.display()
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_ooxml_xlsx_zip_and_html_dashboard() {
        let spec = ReportSpec {
            title: "Продажи за декабрь 2026".into(),
            subtitle: "Сводка по регионам РФ".into(),
            columns: vec!["Город".into(), "Выручка (₽)".into(), "Сделки".into()],
            rows: vec![
                vec![serde_json::json!("Москва"), serde_json::json!(1250000), serde_json::json!(42)],
                vec![serde_json::json!("Санкт-Петербург"), serde_json::json!(890000), serde_json::json!(31)],
            ],
            summary_metrics: vec![],
            add_totals_row: true,
            open_after: false,
        };
        let xlsx = build_xlsx_bytes(&spec);
        // Valid ZIP PK header + contains OOXML worksheet with =SUM formula
        assert_eq!(&xlsx[0..4], b"PK\x03\x04");
        let text = String::from_utf8_lossy(&xlsx);
        assert!(text.contains("SUM(B2:B3)"));
        assert!(text.contains("Москва"));

        let html = build_html_dashboard(&spec, "test.xlsx");
        assert!(html.contains("Продажи за декабрь 2026"));
        assert!(html.contains("1 250 000"));
        assert!(html.contains("bar-fill"));

        // Numeric summary_metrics values returned by LLMs must deserialize cleanly as formatted strings!
        let numeric_metric: ReportMetric = serde_json::from_value(serde_json::json!({
            "label": "Итого",
            "value": 254115.04,
            "hint": "ЦБ РФ"
        }))
        .unwrap();
        assert_eq!(numeric_metric.value, "254 115,04");
    }

    #[test]
    fn totals_row_skips_prices_fx_rates_and_ratios() {
        assert_eq!(classify_column_total("Цена, ₽/мес"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("Курс ЦБ РФ, ₽"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("LTV/CAC"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("ИНН"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("КПП"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("№ счёта"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("Год"), ColumnTotalKind::Skip);
        assert_eq!(classify_column_total("Средний чек"), ColumnTotalKind::Average);
        assert_eq!(classify_column_total("MRR, ₽"), ColumnTotalKind::Sum);
        assert_eq!(classify_column_total("Стоимость, ₽"), ColumnTotalKind::Sum);
        assert_eq!(val_as_f64(&serde_json::json!("−15 000,50 ₽")), Some(-15000.5));
        assert_eq!(val_as_f64(&serde_json::json!("~120 000 ₽")), Some(120000.0));

        let spec = ReportSpec {
            title: "Закупка".into(),
            subtitle: String::new(),
            columns: vec!["Позиция".into(), "Курс ЦБ РФ".into(), "Стоимость, ₽".into()],
            rows: vec![
                vec![serde_json::json!("GPU"), serde_json::json!(81.9), serde_json::json!(100000)],
                vec![serde_json::json!("SSD"), serde_json::json!(12.24), serde_json::json!(50000)],
            ],
            summary_metrics: vec![],
            add_totals_row: true,
            open_after: false,
        };
        let html = build_html_dashboard(&spec, "z.xlsx");
        assert!(html.contains(r#"<td class="num">—</td>"#));
        assert!(!html.contains("94,14"));
        let xlsx_txt = String::from_utf8_lossy(&build_xlsx_bytes(&spec)).into_owned();
        assert!(!xlsx_txt.contains("SUM(B2:B3)"));
        assert!(xlsx_txt.contains("SUM(C2:C3)"));
    }

    #[test]
    fn generates_valid_ooxml_word_docx_with_sections_and_table() {
        let spec = DocumentSpec {
            title: "Коммерческое предложение — ИИ-автоматизация".into(),
            subtitle: "Подготовлено для ООО «Вектор»".into(),
            sections: vec![DocSection {
                heading: "Этапы и стоимость".into(),
                paragraphs: vec!["Внедрение занимает 10 рабочих дней.".into()],
                bullets: vec!["Интеграция с 1С и Telegram".into(), "152-ФЗ локальный голос".into()],
                table_columns: vec!["Этап".into(), "Срок".into(), "Стоимость, ₽".into()],
                table_rows: vec![vec![
                    serde_json::json!("Пилот"),
                    serde_json::json!("5 дней"),
                    serde_json::json!(150000),
                ]],
            }],
            open_after: false,
        };
        let bytes = build_docx_bytes(&spec);
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        let txt = String::from_utf8_lossy(&bytes);
        assert!(txt.contains("word/document.xml"));
        assert!(txt.contains("Коммерческое предложение"));
        assert!(txt.contains("Интеграция с 1С"));
        let preview = build_document_html_preview(&spec, "kp.docx");
        assert!(preview.contains("Коммерческое предложение"));
        assert!(preview.contains("150 000"));
    }

    #[test]
    fn xml_and_html_escape_special_chars_in_xlsx_and_docx() {
        let spec = ReportSpec {
            title: r#"<ООО "Ромашка" & Сыновья> — ИНН 7707083893"#.into(),
            subtitle: "Проверка <script>alert(1)</script> & спецсимволов".into(),
            columns: vec!["Контрагент".into(), "ИНН".into(), "Сумма, ₽".into()],
            rows: vec![
                vec![serde_json::json!(r#"ООО "А & Б""#), serde_json::json!(7707083893i64), serde_json::json!("−15 000,50 ₽")],
                vec![serde_json::json!("<ИП Иванов>"), serde_json::json!(5001007322i64), serde_json::json!(115000.50)],
            ],
            summary_metrics: vec![],
            add_totals_row: true,
            open_after: false,
        };
        let xlsx_txt = String::from_utf8_lossy(&build_xlsx_bytes(&spec)).into_owned();
        assert!(xlsx_txt.contains("ООО &quot;А &amp; Б&quot;"));
        assert!(xlsx_txt.contains("&lt;ИП Иванов&gt;"));
        assert!(!xlsx_txt.contains("SUM(B2:B3)"), "INN column must never be summed");
        assert!(xlsx_txt.contains("SUM(C2:C3)"), "Amount column must be summed");

        let html = build_html_dashboard(&spec, "x.xlsx");
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("100 000")); // -15000.50 + 115000.50 = 100 000!
    }
}
