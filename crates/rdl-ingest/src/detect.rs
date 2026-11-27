//! Format detection from content (magic bytes), cross-checked against the
//! file extension so a renamed binary is not ingested as CSV (US-4.2).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv { delimiter: u8 },
    Json,
    Ndjson,
    Parquet,
    Xlsx,
    // Documents (US-3.3): stored and scanned, not parsed into tables.
    Pdf,
    Docx,
    Png,
    Jpeg,
    Markdown,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Csv { .. } => "csv",
            Format::Json => "json",
            Format::Ndjson => "ndjson",
            Format::Parquet => "parquet",
            Format::Xlsx => "xlsx",
            Format::Pdf => "pdf",
            Format::Docx => "docx",
            Format::Png => "png",
            Format::Jpeg => "jpeg",
            Format::Markdown => "markdown",
        }
    }

    /// A document is kept as uploaded; only datasets become tables.
    pub fn is_document(self) -> bool {
        matches!(
            self,
            Format::Pdf | Format::Docx | Format::Png | Format::Jpeg | Format::Markdown
        )
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DetectError {
    #[error("the file is empty")]
    Empty,
    #[error(
        "unsupported file type; upload CSV, TSV, JSON, NDJSON, Parquet or XLSX data, or a PDF, DOCX, PNG, JPEG or Markdown document"
    )]
    Unsupported,
    #[error("the file content does not match its .{0} extension")]
    ExtensionMismatch(String),
    #[error("text files must be UTF-8 encoded")]
    NotUtf8,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// `head` is the first bytes of the file (≥ 64 KiB when available), `tail`
/// the last 4 bytes, `file_name` the user's original name.
pub fn detect(
    file_name: &str,
    head: &[u8],
    tail: &[u8],
    total_len: u64,
) -> Result<Format, DetectError> {
    if total_len == 0 {
        return Err(DetectError::Empty);
    }
    let ext = extension(file_name);
    let by_content = if head.starts_with(b"PAR1") && tail == b"PAR1" {
        Format::Parquet
    } else if head.starts_with(b"PK\x03\x04") {
        // ZIP container: only accept as XLSX or DOCX, by extension.
        match ext.as_str() {
            "xlsx" => Format::Xlsx,
            "docx" => Format::Docx,
            _ => return Err(DetectError::Unsupported),
        }
    } else if head.starts_with(b"%PDF-") {
        Format::Pdf
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Format::Png
    } else if head.starts_with(b"\xFF\xD8\xFF") {
        Format::Jpeg
    } else if matches!(ext.as_str(), "md" | "markdown") {
        // Markdown is UTF-8 text with no further structure to check.
        text_format(head, &ext)?;
        Format::Markdown
    } else {
        text_format(head, &ext)?
    };
    let ok = match by_content {
        Format::Parquet => ext == "parquet",
        Format::Xlsx => ext == "xlsx",
        Format::Json | Format::Ndjson => matches!(ext.as_str(), "json" | "ndjson" | "jsonl"),
        Format::Csv { .. } => matches!(ext.as_str(), "csv" | "tsv" | "txt"),
        Format::Pdf => ext == "pdf",
        Format::Docx => ext == "docx",
        Format::Png => ext == "png",
        Format::Jpeg => matches!(ext.as_str(), "jpg" | "jpeg"),
        Format::Markdown => matches!(ext.as_str(), "md" | "markdown"),
    };
    if !ok {
        return Err(
            if matches!(
                ext.as_str(),
                "csv"
                    | "tsv"
                    | "txt"
                    | "json"
                    | "ndjson"
                    | "jsonl"
                    | "parquet"
                    | "xlsx"
                    | "pdf"
                    | "docx"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "md"
                    | "markdown"
            ) {
                DetectError::ExtensionMismatch(ext)
            } else {
                DetectError::Unsupported
            },
        );
    }
    Ok(by_content)
}

fn text_format(head: &[u8], ext: &str) -> Result<Format, DetectError> {
    // Allow a UTF-8 BOM; reject NUL bytes (binary) and invalid UTF-8 (allowing
    // a multi-byte sequence cut off at the end of the sample).
    let body = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    if body.contains(&0) {
        return Err(DetectError::Unsupported);
    }
    let text = match std::str::from_utf8(body) {
        Ok(t) => t,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&body[..e.valid_up_to()]).unwrap_or("")
        }
        Err(_) => return Err(DetectError::NotUtf8),
    };
    let trimmed = text.trim_start();
    if trimmed.starts_with('[') {
        return Ok(Format::Json);
    }
    if trimmed.starts_with('{') {
        // One JSON object per line → NDJSON; a single (possibly multi-line) object → JSON.
        let lines: Vec<&str> = trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        let ndjson =
            lines.len() >= 2 && lines.iter().all(|l| l.starts_with('{') && l.ends_with('}'));
        return Ok(if ndjson || ext == "ndjson" || ext == "jsonl" {
            Format::Ndjson
        } else {
            Format::Json
        });
    }
    let first_line = trimmed.lines().next().unwrap_or("");
    let delimiter =
        if ext == "tsv" || (first_line.matches('\t').count() > first_line.matches(',').count()) {
            b'\t'
        } else if first_line.matches(';').count() > first_line.matches(',').count() {
            b';'
        } else {
            b','
        };
    Ok(Format::Csv { delimiter })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(name: &str, content: &[u8]) -> Result<Format, DetectError> {
        let tail = &content[content.len().saturating_sub(4)..];
        detect(name, content, tail, content.len() as u64)
    }

    #[test]
    fn detects_supported_formats() {
        assert_eq!(
            d("a.csv", b"x,y\n1,2\n"),
            Ok(Format::Csv { delimiter: b',' })
        );
        assert_eq!(
            d("a.tsv", b"x\ty\n1\t2\n"),
            Ok(Format::Csv { delimiter: b'\t' })
        );
        assert_eq!(
            d("a.csv", b"x;y;z\n1;2;3\n"),
            Ok(Format::Csv { delimiter: b';' })
        );
        assert_eq!(
            d("a.csv", b"\xEF\xBB\xBFx,y\n1,2\n"),
            Ok(Format::Csv { delimiter: b',' })
        );
        assert_eq!(d("a.json", b"[{\"a\":1}]"), Ok(Format::Json));
        assert_eq!(d("a.json", b"{\"a\":1}\n{\"a\":2}\n"), Ok(Format::Ndjson));
        assert_eq!(d("a.jsonl", b"{\"a\":1}"), Ok(Format::Ndjson));
        assert_eq!(d("a.parquet", b"PAR1....data....PAR1"), Ok(Format::Parquet));
        assert_eq!(d("a.xlsx", b"PK\x03\x04rest"), Ok(Format::Xlsx));
    }

    #[test]
    fn rejects_mismatches_binaries_and_bad_encodings() {
        assert_eq!(d("a.csv", b""), Err(DetectError::Empty));
        assert_eq!(
            d("a.csv", b"PAR1....PAR1"),
            Err(DetectError::ExtensionMismatch("csv".into()))
        );
        // PDFs are documents now (US-3.3); other binaries are still refused.
        assert_eq!(
            d("figure.gif", b"GIF89a...."),
            Err(DetectError::Unsupported)
        );
        assert_eq!(d("a.csv", b"PK\x03\x04zip"), Err(DetectError::Unsupported));
        assert_eq!(d("a.exe", b"MZ\x90\x00\x03"), Err(DetectError::Unsupported));
        assert_eq!(d("a.csv", b"x,y\n\xff\xfe,1\n"), Err(DetectError::NotUtf8));
        assert_eq!(
            d("a.parquet", b"x,y\n1,2"),
            Err(DetectError::ExtensionMismatch("parquet".into()))
        );
        assert_eq!(
            d("a.json", b"x,y\n1,2"),
            Err(DetectError::ExtensionMismatch("json".into()))
        );
        // A multi-byte character cut at the sample boundary is still valid text.
        assert_eq!(
            d("a.csv", "name\nJosé".as_bytes().split_at(10).0),
            Ok(Format::Csv { delimiter: b',' })
        );
    }

    #[test]
    fn documents_are_recognised_by_content_and_extension() {
        assert_eq!(d("paper.pdf", b"%PDF-1.7\n...%%EOF"), Ok(Format::Pdf));
        assert_eq!(
            d("consent.docx", b"PK\x03\x04 word/document.xml"),
            Ok(Format::Docx)
        );
        assert_eq!(d("figure.png", b"\x89PNG\r\n\x1a\n...."), Ok(Format::Png));
        assert_eq!(d("photo.JPG", b"\xFF\xD8\xFF\xE0...."), Ok(Format::Jpeg));
        assert_eq!(
            d("protocol.md", b"# Protocol\n\nSampling by district.\n"),
            Ok(Format::Markdown)
        );
        assert!(Format::Pdf.is_document() && !Format::Csv { delimiter: b',' }.is_document());
        // A renamed file is refused either way round.
        assert_eq!(
            d("paper.csv", b"%PDF-1.7\n"),
            Err(DetectError::ExtensionMismatch("csv".into()))
        );
        assert_eq!(
            d("data.pdf", b"a,b\n1,2\n"),
            Err(DetectError::ExtensionMismatch("pdf".into()))
        );
        assert_eq!(
            d("archive.zip", b"PK\x03\x04...."),
            Err(DetectError::Unsupported)
        );
        assert_eq!(
            d("notes.md", b"\xFF\xFE\x00b"),
            Err(DetectError::Unsupported)
        );
    }
}
