//! Bounded, local-only extraction for attachments received from Telegram.
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const INPUT_LIMIT: usize = 10 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 16 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 32 * 1024;
const INVALID: &str = "Could not read this file.";
const TOO_LARGE: &str = "This file is too large to extract.";
const UNAVAILABLE: &str = "Local extraction is not available for this file.";

type Result<T> = std::result::Result<T, &'static str>;

pub(super) async fn extract(kind: &str, bytes: Vec<u8>) -> Result<String> {
    if bytes.len() > INPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    match kind {
        "docx" | "xlsx" => {
            let kind = kind.to_owned();
            tokio::task::spawn_blocking(move || office(&kind, &bytes))
                .await
                .map_err(|_| INVALID)?
        }
        "image" | "pdf" | "ogg" | "mp3" | "m4a" | "wav" => external(kind, &bytes).await,
        _ => Err(UNAVAILABLE),
    }
}

fn finish(text: String) -> Result<String> {
    let text = text.trim();
    if text.len() > OUTPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    if text.is_empty() {
        return Err("No text could be extracted from this file.");
    }
    Ok(text.to_owned())
}

fn append(out: &mut String, value: &str) -> Result<()> {
    if out.len().saturating_add(value.len()) > OUTPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    out.push_str(value);
    Ok(())
}

fn xml_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .collect()
}

fn office(kind: &str, bytes: &[u8]) -> Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if archive.len() > 1024 {
        return Err(TOO_LARGE);
    }
    let mut total = 0u64;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| INVALID)?;
        total = total.checked_add(entry.size()).ok_or(TOO_LARGE)?;
        if total > EXPANDED_LIMIT {
            return Err(TOO_LARGE);
        }
        names.push(entry.name().to_owned());
    }
    // Reject ambiguous duplicate parts. No archive path is ever written to disk.
    names.sort();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err(INVALID);
    }
    let mut read_part = |name: &str| -> Result<String> {
        let entry = archive.by_name(name).map_err(|_| INVALID)?;
        let mut part = String::new();
        entry
            .take(EXPANDED_LIMIT + 1)
            .read_to_string(&mut part)
            .map_err(|_| INVALID)?;
        if part.len() as u64 > EXPANDED_LIMIT {
            return Err(TOO_LARGE);
        }
        Ok(part)
    };
    let mut out = String::new();
    if kind == "docx" {
        let xml = read_part("word/document.xml")?;
        let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
        let mut paragraph_end = 0;
        for paragraph in doc.descendants().filter(|n| {
            n.has_tag_name((
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
                "p",
            ))
        }) {
            if paragraph.range().start < paragraph_end {
                return Err(INVALID);
            }
            paragraph_end = paragraph.range().end;
            append(&mut out, &xml_text(paragraph))?;
            append(&mut out, "\n")?;
        }
    } else {
        let shared_xml = if names.iter().any(|n| n == "xl/sharedStrings.xml") {
            Some(read_part("xl/sharedStrings.xml")?)
        } else {
            None
        };
        let mut shared = Vec::new();
        if let Some(xml) = &shared_xml {
            let doc = roxmltree::Document::parse(xml).map_err(|_| INVALID)?;
            for item in doc
                .root_element()
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "si")
            {
                shared.push(xml_text(item));
            }
        }
        let sheets: Vec<_> = names
            .iter()
            .filter(|n| {
                n.starts_with("xl/worksheets/sheet")
                    && n.ends_with(".xml")
                    && !n["xl/worksheets/".len()..].contains('/')
            })
            .collect();
        if sheets.is_empty() {
            return Err(INVALID);
        }
        for name in sheets {
            let xml = read_part(name)?;
            let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
            for row in doc
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "row")
            {
                let mut first = true;
                for cell in row
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "c")
                {
                    if !first {
                        append(&mut out, "\t")?;
                    }
                    first = false;
                    let typ = cell.attribute("t").unwrap_or("");
                    let value = if typ == "inlineStr" {
                        xml_text(cell)
                    } else {
                        let value = cell
                            .children()
                            .find(|n| n.is_element() && n.tag_name().name() == "v")
                            .and_then(|n| n.text())
                            .unwrap_or("");
                        if typ == "s" {
                            let index: usize = value.parse().map_err(|_| INVALID)?;
                            shared.get(index).ok_or(INVALID)?.clone()
                        } else {
                            value.to_owned()
                        }
                    };
                    append(&mut out, &value)?;
                }
                append(&mut out, "\n")?;
            }
        }
    }
    finish(out)
}

// No shell, inherited secrets, remote model downloads, or unbounded process output.
async fn run(
    program: &str,
    args: &[&std::ffi::OsStr],
    stdout: &Path,
    stdin: Option<&Path>,
    seconds: u64,
    file_limit: u64,
) -> Result<()> {
    let output = std::fs::File::create(stdout).map_err(|_| UNAVAILABLE)?;
    let input = match stdin {
        Some(path) => Stdio::from(std::fs::File::open(path).map_err(|_| INVALID)?),
        None => Stdio::null(),
    };
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
        .stdin(input)
        .stdout(Stdio::from(output))
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    unsafe {
        command.pre_exec(move || {
            let cpu = libc::rlimit {
                rlim_cur: seconds as libc::rlim_t,
                rlim_max: seconds as libc::rlim_t,
            };
            let size = libc::rlimit {
                rlim_cur: file_limit as libc::rlim_t,
                rlim_max: file_limit as libc::rlim_t,
            };
            if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0
                || libc::setrlimit(libc::RLIMIT_FSIZE, &size) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
    let status = match tokio::time::timeout(Duration::from_secs(seconds), child.wait()).await {
        Ok(status) => status.map_err(|_| INVALID)?,
        Err(_) => {
            let _ = child.kill().await;
            return Err("Local extraction timed out.");
        }
    };
    if !status.success() {
        return Err(INVALID);
    }
    Ok(())
}

async fn external(kind: &str, bytes: &[u8]) -> Result<String> {
    // Tesseract also accepts a text file listing local paths. Never pass an
    // unverified attachment as a file list, even when Telegram labels it a photo.
    if kind == "image"
        && !matches!(
            image::guess_format(bytes),
            Ok(image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP)
        )
    {
        return Err(INVALID);
    }
    if kind == "pdf" && !bytes.starts_with(b"%PDF-") {
        return Err(INVALID);
    }
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let input = dir.path().join("input");
    let output = dir.path().join("output.txt");
    std::fs::File::create(&input)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|_| UNAVAILABLE)?;
    let input_arg = input.as_os_str();
    let stdout = output.as_path();
    match kind {
        "image" => {
            run(
                "tesseract",
                &["stdin".as_ref(), "stdout".as_ref()],
                stdout,
                Some(&input),
                30,
                (OUTPUT_LIMIT + 1) as u64,
            )
            .await?
        }
        "pdf" => {
            run(
                "pdftotext",
                &[input_arg, "-".as_ref()],
                stdout,
                None,
                30,
                (OUTPUT_LIMIT + 1) as u64,
            )
            .await?
        }
        _ => {
            let model = std::env::var_os("RUSHDINO_WHISPER_MODEL")
                .filter(|p| Path::new(p).is_file())
                .ok_or("Local audio transcription is not configured.")?;
            let wav = dir.path().join("audio.wav");
            // Feed bytes on stdin and deny all input protocols except the pipe.
            let format = match kind {
                "ogg" => "ogg",
                "mp3" => "mp3",
                "m4a" => "mov",
                "wav" => "wav",
                _ => return Err(UNAVAILABLE),
            };
            run(
                "ffmpeg",
                &[
                    "-nostdin".as_ref(),
                    "-v".as_ref(),
                    "error".as_ref(),
                    "-protocol_whitelist".as_ref(),
                    "pipe".as_ref(),
                    "-f".as_ref(),
                    format.as_ref(),
                    "-i".as_ref(),
                    "pipe:0".as_ref(),
                    "-t".as_ref(),
                    "600".as_ref(),
                    "-ac".as_ref(),
                    "1".as_ref(),
                    "-ar".as_ref(),
                    "16000".as_ref(),
                    "-f".as_ref(),
                    "wav".as_ref(),
                    wav.as_os_str(),
                ],
                &dir.path().join("ffmpeg.log"),
                Some(&input),
                30,
                20 * 1024 * 1024,
            )
            .await?;
            run(
                "whisper-cli",
                &[
                    "-m".as_ref(),
                    model.as_os_str(),
                    "-f".as_ref(),
                    wav.as_os_str(),
                    "-l".as_ref(),
                    "auto".as_ref(),
                    "-nt".as_ref(),
                    "-np".as_ref(),
                ],
                stdout,
                None,
                120,
                (OUTPUT_LIMIT + 1) as u64,
            )
            .await?;
        }
    }
    let mut text = String::new();
    std::fs::File::open(stdout)
        .and_then(|f| f.take((OUTPUT_LIMIT + 1) as u64).read_to_string(&mut text))
        .map_err(|_| INVALID)?;
    finish(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            zip.start_file(
                *name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn extracts_docx_and_xlsx() {
        let docx = archive(&[(
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello &amp; world</w:t></w:r></w:p></w:body></w:document>"#,
        )]);
        assert_eq!(extract("docx", docx).await.unwrap(), "Hello & world");
        let xlsx = archive(&[("xl/sharedStrings.xml", "<sst><si><t>Shared</t></si></sst>"), ("xl/worksheets/sheet1.xml", "<worksheet><row><c t=\"s\"><v>0</v></c><c t=\"inlineStr\"><is><t>Inline</t></is></c><c><v>42</v></c></row></worksheet>")]);
        assert_eq!(extract("xlsx", xlsx).await.unwrap(), "Shared\tInline\t42");
    }

    #[tokio::test]
    async fn rejects_malformed_and_oversized_files() {
        assert_eq!(
            extract("image", b"list-of-paths.txt".to_vec()).await,
            Err(INVALID)
        );
        assert_eq!(extract("pdf", b"invalid".to_vec()).await, Err(INVALID));
        assert!(extract("docx", b"bad".to_vec()).await.is_err());
        assert!(extract("docx", archive(&[("word/document.xml", "<bad")]))
            .await
            .is_err());
        assert_eq!(
            extract("docx", vec![0; INPUT_LIMIT + 1]).await,
            Err(TOO_LARGE)
        );
        let large = "a".repeat(EXPANDED_LIMIT as usize + 1);
        assert_eq!(
            extract("docx", archive(&[("word/document.xml", &large)])).await,
            Err(TOO_LARGE)
        );
        assert_eq!(extract("unknown", Vec::new()).await, Err(UNAVAILABLE));
    }
}
