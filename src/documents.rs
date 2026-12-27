//! Looks for words inside documents: PDF, Word, Excel, PowerPoint and OpenDocument, the old .doc and .xls too. Each one is read by a
//! program of its own, `rivet-fm --find-inside`, with limits on its time and memory: what a damaged document does to it does not matter here.
use crate::contents;
use calamine::{DataType, Reader};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const MOST_MEMORY: u64 = 1 << 30; // there are up to four at a time
const MOST_SECONDS: u64 = 30;
const MOST_TEXT: u64 = 256 << 20; // of one packed part
const MARK: char = '\u{1e}'; // before the answer, as the libraries may print something too

/// A place in the document, such as "page 3", and the text there.
type Units = Vec<(String, String)>;

/// Whether it is a document, by its first bytes and, for what other files are made of too, by its name.
pub fn is_one(path: &Path, start: &[u8]) -> bool {
    let end = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    start[..start.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
        || start.starts_with(b"PK\x03\x04") && ["docx", "docm", "dotx", "dotm", "xlsx", "xlsm", "xltx", "xltm", "xlsb", "pptx", "pptm", "ppsx", "odt", "ott", "ods", "ots", "odp"].contains(&end.as_str())
        || start.starts_with(b"\xd0\xcf\x11\xe0") && ["doc", "dot", "xls", "xlt"].contains(&end.as_str())
}

/// Has another process look for the words. Ends it when `stop` says so.
pub fn ask(path: &Path, words: &[String], stop: &dyn Fn() -> bool) -> Option<String> {
    // This very program, also when a newer one has taken its place on the disk.
    let mut child = Command::new("/proc/self/exe").arg("--find-inside").arg(path).args(words).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut wait = 1;
    // The answer is one short line, so it never waits for us to read it.
    let done = loop {
        match child.try_wait() { Ok(Some(status)) => break status.success(), Ok(None) => {} Err(_) => break false }
        if stop() { break false; }
        std::thread::sleep(Duration::from_millis(wait));
        wait = (wait * 2).min(20);
    };
    if !done { let _ = child.kill(); let _ = child.wait(); return None; }
    let mut said = String::new();
    child.stdout.take()?.take(1 << 16).read_to_string(&mut said).ok()?;
    said.lines().find_map(|l| l.split_once(MARK)).map(|(_, hit)| hit.to_string())
}

/// rivet-fm --find-inside FILE WORD...
pub fn answer(path: &Path, words: &[String]) {
    for (what, most) in [(libc::RLIMIT_AS, MOST_MEMORY), (libc::RLIMIT_CPU, MOST_SECONDS), (libc::RLIMIT_CORE, 0)] {
        let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: setrlimit only reads the struct it gets.
        unsafe { libc::setrlimit(what, &limit); }
    }
    std::panic::set_hook(Box::new(|_| {}));
    if let Some(hit) = find(path, words) { println!("\n{MARK}{hit}"); }
}

fn find(path: &Path, words: &[String]) -> Option<String> {
    let units = read(path)?;
    // One line for each place, so that words belong together across the lines of a page.
    let text = units.iter().map(|(_, text)| tidy(text)).collect::<Vec<_>>().join("\n");
    let hit = contents::look(Cursor::new(text), words, 1 << 20, &|| false)?;
    let (line, text) = hit.split_once(": ")?;
    let place = &units.get(line.parse::<usize>().ok()? - 1)?.0;
    Some(if place.is_empty() { text.into() } else { format!("{place}: {text}") })
}

/// One line, without the signs that only typesetting needs.
fn tidy(text: &str) -> String {
    let text = text.replace('\u{ad}', "").replace('ﬀ', "ff").replace('ﬁ', "fi").replace('ﬂ', "fl").replace('ﬃ', "ffi").replace('ﬄ', "ffl");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn read(path: &Path) -> Option<Units> {
    let mut start = [0; 4];
    File::open(path).ok()?.read_exact(&mut start).ok()?;
    match &start {
        b"PK\x03\x04" => packed(path),
        b"\xd0\xcf\x11\xe0" => old(path),
        _ => pdf(path),
    }
}

fn pdf(path: &Path) -> Option<Units> {
    let mut doc = pdf_extract::Document::load(path).ok()?;
    if doc.is_encrypted() { doc.decrypt("").ok()?; } // many can be read without a password, but not changed
    Some(doc.get_pages().into_keys().map(|n| {
        let mut text = String::new();
        // What there is of a page that cannot be read to its end counts too.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut out = pdf_extract::PlainTextOutput::new(&mut text);
            let _ = pdf_extract::output_doc_page(&doc, &mut out, n);
        }));
        (format!("page {n}"), text)
    }).collect())
}

fn packed(path: &Path) -> Option<Units> {
    let open = || Some(BufReader::new(File::open(path).ok()?));
    let mut zip = zip::ZipArchive::new(open()?).ok()?;
    let mut names: Vec<String> = zip.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
    names.sort_by(|a, b| crate::list::by_name(a, b));
    let has = |name: &str| names.iter().any(|n| n == name);
    if has("xl/workbook.xml") { return xlsx(calamine::Xlsx::new(open()?).ok()?); }
    if has("xl/workbook.bin") { return Some(sheets(calamine::Xlsb::new(open()?).ok()?)); }
    if has("content.xml") {
        if part(&mut zip, "mimetype").is_some_and(|m| m.contains("spreadsheet")) { return Some(sheets(calamine::Ods::new(open()?).ok()?)); }
        return paragraphs(&part(&mut zip, "content.xml")?, "");
    }
    let mut units = vec![];
    for name in &names {
        let Some(short) = name.strip_suffix(".xml") else { continue };
        let place = if let Some(n) = short.strip_prefix("ppt/slides/slide") { format!("slide {n}") }
            else if short.strip_prefix("word/").is_some_and(|s| ["document", "header", "footer", "footnotes", "endnotes", "comments"].contains(&s.trim_end_matches(|c: char| c.is_ascii_digit()))) { String::new() }
            else { continue };
        if let Some(text) = part(&mut zip, name) { units.extend(paragraphs(&text, &place).unwrap_or_default()); }
    }
    Some(units)
}

fn part(zip: &mut zip::ZipArchive<impl Read + Seek>, name: &str) -> Option<String> {
    let mut text = vec![];
    zip.by_name(name).ok()?.take(MOST_TEXT).read_to_end(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// The paragraphs of Word and PowerPoint, whose text is in elements `t`, and of OpenDocument, where it is all there is.
fn paragraphs(xml: &str, place: &str) -> Option<Units> {
    let xml = roxmltree::Document::parse(xml).ok()?;
    let open = xml.root_element().tag_name().name() == "document-content";
    let mut units: Units = vec![];
    for node in xml.descendants() {
        let name = node.tag_name().name();
        if node.is_element() && (name == "p" || open && name == "h") { units.push((place.into(), String::new())); }
        let Some((_, text)) = units.last_mut() else { continue };
        if node.is_element() && ["tab", "br", "cr", "s", "line-break"].contains(&name) { text.push(' '); }
        else if node.is_text() && (open || node.parent().is_some_and(|p| p.tag_name().name() == "t")) { text.push_str(node.text().unwrap_or_default()); }
    }
    Some(units)
}

fn cell(value: &impl DataType) -> String {
    // Shown as Excel has it only now and then: "2026-12-27", "2026-12-27 14:05"
    if value.is_datetime() && let Some(t) = value.as_datetime() { return t.format("%Y-%m-%d %H:%M").to_string().trim_end_matches(" 00:00").into(); }
    if let Some(b) = value.get_bool() { return if b { "TRUE" } else { "FALSE" }.into(); }
    if let Some(f) = value.get_float() { return f.to_string(); }
    if let Some(i) = value.get_int() { return i.to_string(); }
    value.get_string().unwrap_or_default().into()
}

fn row(units: &mut Units, sheet: &str, number: usize, cells: &[String]) {
    let text = cells.iter().filter(|c| !c.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" | ");
    if !text.is_empty() { units.push((format!("{} row {number}", tidy(sheet).replace(": ", " ")), text)); }
}

/// Cell by cell: a sheet with something in its last corner would not fit in memory as a whole.
fn xlsx(mut book: calamine::Xlsx<BufReader<File>>) -> Option<Units> {
    let mut units = vec![];
    for sheet in book.sheet_names() {
        let Ok(mut cells) = book.worksheet_cells_reader(&sheet) else { continue };
        let (mut at, mut line) = (0, vec![]);
        while let Ok(Some(c)) = cells.next_cell() {
            if c.get_position().0 != at { row(&mut units, &sheet, at as usize + 1, &line); line.clear(); at = c.get_position().0; }
            line.push(cell(c.get_value()));
        }
        row(&mut units, &sheet, at as usize + 1, &line);
    }
    Some(units)
}

fn sheets<R: Read + Seek>(mut book: impl Reader<R>) -> Units {
    let mut units = vec![];
    for sheet in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&sheet) else { continue };
        let first = range.start().map_or(0, |s| s.0) as usize + 1;
        for (i, line) in range.rows().enumerate() { row(&mut units, &sheet, first + i, &line.iter().map(cell).collect::<Vec<_>>()); }
    }
    units
}

/// Word and Excel up to 2003.
fn old(path: &Path) -> Option<Units> {
    let mut file = cfb::open(path).ok()?;
    if !file.is_stream("/WordDocument") { return Some(sheets(calamine::Xls::new(BufReader::new(File::open(path).ok()?)).ok()?)); }
    let mut stream = |name: &str| { let mut all = vec![]; file.open_stream(name).ok()?.read_to_end(&mut all).ok()?; Some(all) };
    let main = stream("/WordDocument")?;
    let table = if u16_at(&main, 0x0a)? & 0x200 != 0 { stream("/1Table") } else { stream("/0Table") };
    let text = word(&main, table.as_deref())?;
    Some(text.split(['\r', '\u{7}', '\u{c}']).map(|p| (String::new(), p.to_string())).collect())
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?)) }
fn u32_at(b: &[u8], at: usize) -> Option<usize> { Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize) }

/// The text of a .doc. The file header leads to a table of pieces, each in Windows-1252 or UTF-16.
fn word(main: &[u8], table: Option<&[u8]>) -> Option<String> {
    if u16_at(main, 0x0a)? & 0x100 != 0 { return None; } // it has a password
    let mut text = String::new();
    if u16_at(main, 0)? == 0xa5ec {
        let table = table?;
        let (mut at, size) = (u32_at(main, 0x1a2)?, u32_at(main, 0x1a6)?);
        let end = at.checked_add(size)?;
        while *table.get(at)? == 1 { at += 3 + u16_at(table, at + 1)? as usize; if at >= end { return None; } }
        let (pieces, at) = (u32_at(table, at + 1)?.checked_sub(4)? / 12, at + 5);
        for i in 0..pieces {
            let count = u32_at(table, at + 4 * (i + 1))?.checked_sub(u32_at(table, at + 4 * i)?)?;
            let from = u32_at(table, at + 4 * (pieces + 1) + 8 * i + 2)?;
            if from & 0x4000_0000 != 0 { let from = (from & !0x4000_0000) / 2; text.extend(main.get(from..from.checked_add(count)?)?.iter().map(windows)); }
            else { text += &String::from_utf16_lossy(&main.get(from..from.checked_add(count.checked_mul(2)?)?)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>()); }
        }
    } else { text.extend(main.get(u32_at(main, 0x18)?..u32_at(main, 0x1c)?)?.iter().map(windows)); } // Word 6 and 95
    // A field is its instruction between the signs 13 and 14, then what it shows until 15.
    let mut fields = vec![];
    Some(text.chars().filter_map(|c| match c {
        '\u{13}' => { fields.push(true); None }
        '\u{14}' => { if let Some(f) = fields.last_mut() { *f = false; } None }
        '\u{15}' => { fields.pop(); None }
        _ if fields.contains(&true) => None,
        '\u{b}' | '\u{a0}' => Some(' '),
        '\u{1e}' => Some('-'),
        '\u{0}'..='\u{6}' | '\u{8}' | '\u{1f}' => None,
        c => Some(c),
    }).collect())
}

fn windows(b: &u8) -> char {
    match b { 0x80..=0x9f => "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ".chars().nth(*b as usize - 0x80).unwrap_or(' '), _ => *b as char }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn place(name: &str) -> PathBuf { std::env::temp_dir().join(format!("rivet-doc-{}-{name}", std::process::id())) }
    fn look(path: &Path, text: &str) -> Option<String> { find(path, &contents::words(text)) }

    fn zipped(name: &str, parts: &[(&str, &str)]) -> PathBuf {
        let path = place(name);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (part, text) in parts { zip.start_file(*part, zip::write::SimpleFileOptions::default()).unwrap(); zip.write_all(text.as_bytes()).unwrap(); }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn word_and_others() {
        let p = zipped("a.docx", &[("word/document.xml", r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>The feed</w:t></w:r><w:r><w:t xml:space="preserve"> water</w:t><w:tab/><w:t>pump &amp; valve</w:t></w:r></w:p><w:p><w:r><w:instrText>SECRET</w:instrText><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#), ("word/footer1.xml", r#"<w:ftr xmlns:w="w"><w:p><w:t>Rev 7</w:t></w:p></w:ftr>"#)]);
        assert_eq!(look(&p, "\"feed water pump\"").unwrap(), "The feed water pump & valve");
        assert!(look(&p, "second \"rev 7\"").is_some() && look(&p, "secret").is_none() && look(&p, "document").is_none());
        let q = zipped("a.odt", &[("mimetype", "application/vnd.oasis.opendocument.text"), ("content.xml", r#"<o:document-content xmlns:o="o" xmlns:t="t"><o:body><t:h>Boiler</t:h><t:p>Low <t:span>water</t:span><t:s/>cutoff</t:p></o:body></o:document-content>"#)]);
        assert_eq!(look(&q, "\"low water cutoff\"").unwrap(), "Low water cutoff");
        let r = zipped("a.pptx", &[("ppt/slides/slide10.xml", r#"<s xmlns:a="a"><a:p><a:t>Ten</a:t></a:p></s>"#), ("ppt/slides/slide2.xml", r#"<s xmlns:a="a"><a:p><a:t>Two</a:t></a:p></s>"#)]);
        assert_eq!(look(&r, "ten").unwrap(), "slide 10: Ten");
        for f in [p, q, r] { std::fs::remove_file(f).unwrap(); }
    }

    #[test]
    fn excel() {
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>Supply</t></is></c></row><row r="7"><c r="A7" s="1"><v>46383</v></c><c r="B7"><v>44.1</v></c></row><row r="1048576"><c r="XFD1048576" t="s"><v>0</v></c></row></sheetData></worksheet>"#;
        let p = zipped("a.xlsx", &[("[Content_Types].xml", "<Types/>"),
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Log 2" sheetId="1" r:id="r1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>Chiller 1</t></si></sst>"#),
            ("xl/styles.xml", r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#),
            ("xl/worksheets/sheet1.xml", sheet)]);
        assert_eq!(look(&p, "chiller supply").unwrap(), "Log 2 row 1: Chiller 1 | Supply");
        assert_eq!(look(&p, "44.1").unwrap(), "Log 2 row 7: 2026-12-27 | 44.1");
        std::fs::remove_file(p).unwrap();
    }

    fn ole(name: &str, streams: &[(&str, &[u8])]) -> PathBuf {
        let path = place(name);
        let mut file = cfb::create(&path).unwrap();
        for (name, data) in streams { file.create_stream(name).unwrap().write_all(data).unwrap(); }
        file.flush().unwrap();
        path
    }

    #[test]
    fn old_word() {
        let mut main = vec![0u8; 0x400];
        main[..2].copy_from_slice(&0xa5ecu16.to_le_bytes());
        main[0x0b] = 2; // 1Table
        let (one, two) = (b"Feed \x93pump\x94\rSee \x13 PAGE x \x14nine\x15 ".as_slice(), "wide K\u{e4}lte\r".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
        main.extend(one);
        if main.len() % 2 == 1 { main.push(0); }
        let second = main.len() as u32;
        main.extend(&two);
        let (a, b) = (one.len() as u32, one.len() as u32 + two.len() as u32 / 2);
        let mut table = vec![1, 2, 0, 9, 9, 2];
        table.extend((3 * 4 + 2 * 8u32).to_le_bytes());
        for cp in [0, a, b] { table.extend(cp.to_le_bytes()); }
        for fc in [0x400 * 2 | 0x4000_0000, second] { table.extend([0, 0]); table.extend(fc.to_le_bytes()); table.extend([0, 0]); }
        main[0x1a6..0x1aa].copy_from_slice(&(table.len() as u32).to_le_bytes());
        let p = ole("a.doc", &[("/WordDocument", &main), ("/1Table", &table)]);
        assert_eq!(look(&p, "feed").unwrap(), "Feed “pump”");
        assert_eq!(look(&p, "\"nine wide kälte\"").unwrap(), "See nine wide Kälte");
        assert!(look(&p, "page").is_none());
        // Cut off or changed anywhere, it never brings the program down.
        for n in (0..main.len()).step_by(7) { word(&main[..n], Some(&table)); }
        for n in 0..table.len() { word(&main, Some(&table[..n])); let mut t = table.clone(); t[n] = 0xff; word(&main, Some(&t)); }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn old_excel() {
        let record = |kind: u16, data: &[u8]| [&kind.to_le_bytes()[..], &(data.len() as u16).to_le_bytes(), data].concat();
        let begin = |what: u8| record(0x809, &[0, 6, what, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let head = [begin(5), record(0x42, &[0xb0, 4])].concat();
        let start = (head.len() + 4 + 8 + 3 + 4) as u32;
        let mut book = [head, record(0x85, &[&start.to_le_bytes()[..], &[0, 0, 3, 0], b"Log"].concat()), record(0x0a, &[])].concat();
        book.extend([begin(0x10), record(0x204, &[&[4, 0, 0, 0, 0, 0, 5, 0, 0][..], b"Tower"].concat()), record(0x203, &[&[4, 0, 1, 0, 0, 0][..], &7.25f64.to_le_bytes()].concat()), record(0x0a, &[])].concat());
        let p = ole("a.xls", &[("/Workbook", &book)]);
        assert_eq!(look(&p, "tower").unwrap(), "Log row 5: Tower | 7.25");
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn portable() {
        let page = |t: &str| { let s = format!("BT /F1 12 Tf 72 700 Td ({t}) Tj 0 -14 Td (and more) Tj ET"); format!("<</Length {}>>stream\n{s}\nendstream", s.len()) };
        let parts = ["<</Type/Catalog/Pages 2 0 R>>".into(), "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2/MediaBox[0 0 612 792]/Resources<</Font<</F1 7 0 R>>>>>>".into(), "<</Type/Page/Parent 2 0 R/Contents 5 0 R>>".into(), "<</Type/Page/Parent 2 0 R/Contents 6 0 R>>".into(), page("First page"), page("Steam trap survey"), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string()];
        let (mut pdf, mut places) = (String::from("%PDF-1.4\n"), vec![]);
        for (i, p) in parts.iter().enumerate() { places.push(pdf.len()); pdf += &format!("{} 0 obj\n{p}\nendobj\n", i + 1); }
        let table = pdf.len();
        pdf += &format!("xref\n0 8\n0000000000 65535 f \n{}trailer\n<</Size 8/Root 1 0 R>>\nstartxref\n{table}\n%%EOF", places.iter().map(|p| format!("{p:010} 00000 n \n")).collect::<String>());
        let p = place("a.pdf");
        std::fs::write(&p, &pdf).unwrap();
        assert!(is_one(&p, pdf.as_bytes()));
        assert_eq!(look(&p, "\"survey and more\"").unwrap(), "page 2: Steam trap survey and more");
        assert!(look(&p, "\"page steam\"").is_none());
        std::fs::remove_file(p).unwrap();
    }
}
