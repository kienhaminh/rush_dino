//! The links a widget may name: a page or Space file a button opens, and the Space file a
//! table or chart reads.

/// How every Space file link starts: `rushdino://space/<spaceId>/<url-encoded path>`, the
/// same link a bot writes for a file in a message.
pub const SPACE_LINK: &str = "rushdino://space/";

/// A file in a Space, by the Space's id and its path inside the Space folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpaceFile {
    pub space_id: String,
    pub path: String,
}

impl SpaceFile {
    /// The file's own name, the last step of its path.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// Encode a file path as one URL segment, including any directory separators.
pub fn space_file_link(space_id: &str, path: &str) -> String {
    let encoded: String = path
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("{SPACE_LINK}{space_id}/{encoded}")
}

/// The Space file a link names, or `None` when it is not a Space file link or its path would
/// leave the Space folder (an absolute path, a `..` step, a backslash…).
pub fn space_file(link: &str) -> Option<SpaceFile> {
    let (space_id, path) = link.trim().strip_prefix(SPACE_LINK)?.split_once('/')?;
    let path = percent_decode(path)?;
    (!space_id.is_empty() && space_relative_path(&path)).then(|| SpaceFile {
        space_id: space_id.to_owned(),
        path,
    })
}

/// Whether a button may open the link: a web page or a Space file.
pub fn openable(link: &str) -> bool {
    let link = link.trim();
    ["https://", "http://"]
        .iter()
        .any(|scheme| link.len() > scheme.len() && link.starts_with(scheme))
        || space_file(link).is_some()
}

/// The `.csv` or `.json` Space file a table or chart reads.
pub fn data_file(link: &str) -> Result<SpaceFile, String> {
    let file = space_file(link).ok_or_else(|| {
        format!("`file` must be a Space file link, {SPACE_LINK}<spaceId>/<url-encoded path>")
    })?;
    if crate::data::format_of(&file.path).is_none() {
        return Err("`file` must be a .csv or .json file".to_owned());
    }
    Ok(file)
}

/// A path relative to the Space folder that stays inside it.
pub fn space_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|step| !step.is_empty() && step != "." && step != "..")
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_links_encode_path_bytes_and_keep_validation_separate() {
        let path = "a-_.~/Việt #100%.txt";
        let link = space_file_link("s", path);
        assert_eq!(
            link,
            "rushdino://space/s/a-_.~%2FVi%E1%BB%87t%20%23100%25.txt"
        );
        assert_eq!(space_file(&link).map(|file| file.path), Some(path.into()));
        assert_eq!(space_file_link("s", "."), "rushdino://space/s/.");
        for invalid in [
            "", ".", "..", "a/../b", "a//b", "/a", "a/", "c:", "a\\b", "a\nb",
        ] {
            assert!(space_file(&space_file_link("s", invalid)).is_none());
        }
    }
}
