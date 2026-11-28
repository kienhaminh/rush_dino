/// Bytes checked for a NUL when deciding a file is binary.
const BINARY_PROBE_BYTES: usize = 8192;
const UTF8_BOM: &str = "\u{feff}";

/// How a file ends its lines; `edit` and `write` keep it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// No line break at all.
    None,
    Lf,
    Crlf,
    /// Both kinds; text is kept exactly as found.
    Mixed,
}

/// A decoded text file: `text` has LF line breaks (unless `Mixed`) and no BOM.
#[derive(Debug, Clone)]
pub struct TextFile {
    pub text: String,
    pub ending: LineEnding,
    pub bom: bool,
}

impl TextFile {
    /// Decodes UTF-8 text, refusing binary content.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, String> {
        let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
        if probe.contains(&0) {
            return Err(format!("is a binary file ({} bytes)", bytes.len()));
        }
        let raw = std::str::from_utf8(bytes)
            .map_err(|_| format!("is not UTF-8 text ({} bytes)", bytes.len()))?;
        let (bom, raw) = match raw.strip_prefix(UTF8_BOM) {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let ending = line_ending(raw);
        let text = if ending == LineEnding::Crlf {
            raw.replace("\r\n", "\n")
        } else {
            raw.to_owned()
        };
        Ok(Self { text, ending, bom })
    }

    /// Encodes `text` (LF breaks) back in this file's line ending and BOM.
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let body = match self.ending {
            LineEnding::Crlf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
            LineEnding::Lf => text.replace("\r\n", "\n"),
            LineEnding::None | LineEnding::Mixed => text.to_owned(),
        };
        let mut out = String::with_capacity(body.len() + 3);
        if self.bom {
            out.push_str(UTF8_BOM);
        }
        out.push_str(&body);
        out.into_bytes()
    }

    /// Brings agent-supplied text into this file's LF-normalized form.
    pub(super) fn normalize(&self, text: &str) -> String {
        if self.ending == LineEnding::Crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        }
    }
}

fn line_ending(text: &str) -> LineEnding {
    let lf = text.matches('\n').count();
    let crlf = text.matches("\r\n").count();
    match (lf, crlf) {
        (0, _) => LineEnding::None,
        (_, 0) => LineEnding::Lf,
        (lf, crlf) if lf == crlf => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}
