//! The bundle file. It starts with `RDSTATE\0`, a little-endian `u32` length and a JSON header
//! that can be read without the key (format, key derivation, the manifest). Everything after it
//! is encrypted with ChaCha20-Poly1305 in frames of at most [`CHUNK_BYTES`]: each frame is a
//! last-frame flag, a little-endian `u32` length and the sealed bytes. A frame's nonce is a
//! random prefix, the frame's number and the flag, and the header is the associated data of
//! every frame, so a changed header, a reordered or missing frame, or a cut file fails to open.
//! Format 2 prefixes each encrypted plaintext frame with an encoding byte: 0 for raw bytes
//! or 1 for a complete raw DEFLATE stream. Each stream expands to at most 64 KiB.
//!
//! Inside the encryption is a list of entries (a file with its mode and size, or a folder) under
//! `/`-separated relative paths, then a trailer that counts them and hashes their bytes.

use std::io::{self, Read, Write};

use base64::Engine as _;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};

use super::Manifest;

pub(crate) const MAGIC: &[u8; 8] = b"RDSTATE\0";
/// The bundle format this build writes and reads.
pub const FORMAT: u32 = 1;
pub(super) const COMPRESSED_FORMAT: u32 = 2;
const CHUNK_BYTES: usize = 64 * 1024;
const TAG_LEN: usize = 16;
const PREFIX_LEN: usize = 7;
const MAX_HEADER_BYTES: u32 = 1024 * 1024;
const MAX_PATH_BYTES: usize = 4096;
/// PBKDF2-HMAC-SHA256 rounds for a passphrase (OWASP's figure for SHA-256).
pub const PBKDF2_ITERATIONS: u32 = 600_000;
/// The most rounds a header may ask for, so a crafted bundle cannot stall the server.
const MAX_PBKDF2_ITERATIONS: u32 = 10_000_000;

const ENTRY_END: u8 = 0;
const ENTRY_FILE: u8 = 1;
const ENTRY_DIR: u8 = 2;

/// What opens a bundle: a one-time key a desktop makes for one transfer, or a passphrase the
/// operator types for a bundle kept as a file.
pub enum BundleKey {
    Raw([u8; 32]),
    Passphrase(String),
}

impl BundleKey {
    /// A one-time key given as base64 (standard or URL-safe) of 32 bytes.
    pub fn from_base64(text: &str) -> io::Result<Self> {
        let text = text.trim();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text))
            .map_err(|_| invalid("the transfer key is not base64"))?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| invalid("the transfer key must be 32 bytes"))?;
        Ok(Self::Raw(key))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Kdf {
    /// The key itself, handed over with the transfer.
    Raw,
    Pbkdf2Sha256 {
        iterations: u32,
        salt: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub format: u32,
    pub kdf: Kdf,
    pub nonce_prefix: String,
    pub chunk_bytes: u32,
    pub manifest: Manifest,
}

impl Header {
    pub(super) fn enable_compression(&mut self) {
        self.format = COMPRESSED_FORMAT;
    }
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Trailer {
    entries: u64,
    bytes: u64,
    sha256: String,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .expect("the system random source works");
    bytes
}

/// A new random one-time key.
pub fn random_key() -> [u8; 32] {
    random()
}

/// The header for a new bundle opened by `key`, and the 32-byte key that encrypts it.
pub fn new_header(manifest: Manifest, key: &BundleKey) -> (Header, [u8; 32]) {
    let b64 = &base64::engine::general_purpose::STANDARD;
    let (kdf, secret) = match key {
        BundleKey::Raw(secret) => (Kdf::Raw, *secret),
        BundleKey::Passphrase(_) => {
            let salt: [u8; 16] = random();
            let kdf = Kdf::Pbkdf2Sha256 {
                iterations: PBKDF2_ITERATIONS,
                salt: b64.encode(salt),
            };
            let secret = derive(&kdf, key).expect("a fresh header's derivation is valid");
            (kdf, secret)
        }
    };
    let prefix: [u8; PREFIX_LEN] = random();
    let header = Header {
        format: FORMAT,
        kdf,
        nonce_prefix: b64.encode(prefix),
        chunk_bytes: CHUNK_BYTES as u32,
        manifest,
    };
    (header, secret)
}

/// The 32-byte key `key` gives for a bundle whose header names `kdf`.
pub fn derive(kdf: &Kdf, key: &BundleKey) -> io::Result<[u8; 32]> {
    match (kdf, key) {
        (Kdf::Raw, BundleKey::Raw(secret)) => Ok(*secret),
        (Kdf::Pbkdf2Sha256 { iterations, salt }, BundleKey::Passphrase(passphrase)) => {
            let rounds = std::num::NonZeroU32::new(*iterations)
                .filter(|rounds| rounds.get() <= MAX_PBKDF2_ITERATIONS)
                .ok_or_else(|| invalid("the bundle's key derivation is out of range"))?;
            let salt = base64::engine::general_purpose::STANDARD
                .decode(salt)
                .map_err(|_| invalid("the bundle's salt is not base64"))?;
            let mut secret = [0u8; 32];
            ring::pbkdf2::derive(
                ring::pbkdf2::PBKDF2_HMAC_SHA256,
                rounds,
                &salt,
                passphrase.as_bytes(),
                &mut secret,
            );
            Ok(secret)
        }
        (Kdf::Raw, BundleKey::Passphrase(_)) => Err(invalid(
            "this bundle opens with the one-time key of the transfer that made it, not a passphrase",
        )),
        (Kdf::Pbkdf2Sha256 { .. }, BundleKey::Raw(_)) => {
            Err(invalid("this bundle opens with its passphrase"))
        }
    }
}

/// The header's nonce prefix, after checking that this version reads its frames.
fn nonce_prefix(header: &Header) -> io::Result<[u8; PREFIX_LEN]> {
    if !matches!(header.format, FORMAT | COMPRESSED_FORMAT) {
        return Err(invalid("the bundle uses an unsupported format"));
    }
    if header.chunk_bytes as usize != CHUNK_BYTES {
        return Err(invalid(
            "the bundle uses a frame size this version does not read",
        ));
    }
    base64::engine::general_purpose::STANDARD
        .decode(&header.nonce_prefix)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| invalid("the bundle's nonce prefix is malformed"))
}

fn cipher(secret: &[u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, secret).expect("a 32-byte key"))
}

fn nonce(prefix: &[u8; PREFIX_LEN], counter: u32, last: bool) -> Nonce {
    let mut bytes = [0u8; NONCE_LEN];
    bytes[..PREFIX_LEN].copy_from_slice(prefix);
    bytes[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&counter.to_be_bytes());
    bytes[NONCE_LEN - 1] = u8::from(last);
    Nonce::assume_unique_for_key(bytes)
}

/// Reads the plain header; the rest of `input` is the encrypted stream.
pub fn read_header<R: Read>(input: &mut R) -> io::Result<(Header, Vec<u8>)> {
    let mut magic = [0u8; 8];
    input
        .read_exact(&mut magic)
        .map_err(|_| invalid("this is not a RushDino state bundle"))?;
    if &magic != MAGIC {
        return Err(invalid("this is not a RushDino state bundle"));
    }
    let mut len = [0u8; 4];
    input.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len == 0 || len > MAX_HEADER_BYTES {
        return Err(invalid("the bundle's header is malformed"));
    }
    let mut raw = vec![0u8; len as usize];
    input
        .read_exact(&mut raw)
        .map_err(|_| invalid("the bundle is cut short"))?;
    let header: Header = serde_json::from_slice(&raw)
        .map_err(|error| invalid(format!("the bundle's header is malformed: {error}")))?;
    Ok((header, raw))
}

// High diversity in a small sample is a cheap hint to avoid spending CPU on media or ciphertext.
fn likely_compressible(bytes: &[u8]) -> bool {
    if bytes.len() < 1024 {
        return true;
    }
    let mut seen = [false; 256];
    for &byte in bytes.iter().take(4096) {
        seen[byte as usize] = true;
    }
    seen.into_iter().filter(|present| *present).count() < 250
}

/// Encrypts what is written to it into frames after the header.
pub struct SealingWriter<W: Write> {
    out: W,
    key: LessSafeKey,
    aad: Vec<u8>,
    prefix: [u8; PREFIX_LEN],
    counter: u32,
    buf: Vec<u8>,
    frame: Vec<u8>,
    compression: bool,
    sensitive: bool,
    compressor: Compress,
}

impl<W: Write> SealingWriter<W> {
    /// Writes the header to `out` and returns the writer for the encrypted stream.
    pub fn create(mut out: W, header: &Header, secret: &[u8; 32]) -> io::Result<Self> {
        let raw = serde_json::to_vec(header).map_err(io::Error::other)?;
        let prefix = nonce_prefix(header)?;
        out.write_all(MAGIC)?;
        out.write_all(&(raw.len() as u32).to_le_bytes())?;
        out.write_all(&raw)?;
        Ok(Self {
            out,
            key: cipher(secret),
            aad: raw,
            prefix,
            counter: 0,
            buf: Vec::with_capacity(CHUNK_BYTES),
            frame: Vec::with_capacity(CHUNK_BYTES + 1 + TAG_LEN),
            compression: header.format == COMPRESSED_FORMAT,
            sensitive: false,
            compressor: Compress::new(Compression::fast(), false),
        })
    }

    /// Flush a frame before changing sensitivity so secrets never share a compression context.
    pub(super) fn set_sensitive(&mut self, sensitive: bool) -> io::Result<()> {
        if self.sensitive != sensitive {
            if !self.buf.is_empty() {
                self.seal(false)?;
            }
            self.sensitive = sensitive;
        }
        Ok(())
    }

    fn seal(&mut self, last: bool) -> io::Result<()> {
        self.frame.clear();
        if self.compression {
            // The encoding marker is encrypted and authenticated along with the frame.
            self.frame.resize(CHUNK_BYTES + 1, 0);
            let compressed =
                if !self.sensitive && !self.buf.is_empty() && likely_compressible(&self.buf) {
                    self.compressor.reset();
                    let status = self
                        .compressor
                        .compress(&self.buf, &mut self.frame[1..], FlushCompress::Finish)
                        .map_err(|_| io::Error::other("cannot compress the bundle"))?;
                    if status == Status::StreamEnd
                        && self.compressor.total_in() as usize == self.buf.len()
                        && (self.compressor.total_out() as usize) < self.buf.len()
                    {
                        Some(self.compressor.total_out() as usize)
                    } else {
                        None
                    }
                } else {
                    None
                };
            if let Some(len) = compressed {
                self.frame[0] = 1;
                self.frame.truncate(len + 1);
            } else {
                self.frame.clear();
                self.frame.push(0);
                self.frame.extend_from_slice(&self.buf);
            }
        } else {
            self.frame.extend_from_slice(&self.buf);
        }
        self.key
            .seal_in_place_append_tag(
                nonce(&self.prefix, self.counter, last),
                Aad::from(&self.aad),
                &mut self.frame,
            )
            .map_err(|_| io::Error::other("cannot encrypt the bundle"))?;
        self.out.write_all(&[u8::from(last)])?;
        self.out
            .write_all(&(self.frame.len() as u32).to_le_bytes())?;
        self.out.write_all(&self.frame)?;
        self.buf.clear();
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| io::Error::other("the bundle is too large"))?;
        Ok(())
    }

    /// Seals the last frame and returns the output.
    pub fn finish(mut self) -> io::Result<W> {
        self.seal(true)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for SealingWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut remaining = data;
        while !remaining.is_empty() {
            if self.buf.len() == CHUNK_BYTES {
                self.seal(false)?;
            }
            let take = remaining.len().min(CHUNK_BYTES - self.buf.len());
            self.buf.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Decrypts the frames after the header; refuses a frame that does not open, a stream that
/// ends before its last frame and anything after it.
pub struct OpeningReader<R: Read> {
    input: R,
    key: LessSafeKey,
    aad: Vec<u8>,
    prefix: [u8; PREFIX_LEN],
    counter: u32,
    plain: Vec<u8>,
    pos: usize,
    done: bool,
    compression: bool,
    frame: Vec<u8>,
    decoder: Decompress,
}

impl<R: Read> OpeningReader<R> {
    pub fn new(
        input: R,
        header: &Header,
        raw_header: Vec<u8>,
        secret: &[u8; 32],
    ) -> io::Result<Self> {
        let prefix = nonce_prefix(header)?;
        Ok(Self {
            input,
            key: cipher(secret),
            aad: raw_header,
            prefix,
            counter: 0,
            plain: Vec::new(),
            pos: 0,
            done: false,
            compression: header.format == COMPRESSED_FORMAT,
            frame: Vec::with_capacity(CHUNK_BYTES + 1 + TAG_LEN),
            decoder: Decompress::new(false),
        })
    }

    fn next_frame(&mut self) -> io::Result<()> {
        let mut head = [0u8; 5];
        self.input
            .read_exact(&mut head)
            .map_err(|_| invalid("the bundle is cut short"))?;
        let last = match head[0] {
            0 => false,
            1 => true,
            _ => return Err(invalid("the bundle was changed or is damaged")),
        };
        let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let marker_len = usize::from(self.compression);
        if !(TAG_LEN + marker_len..=CHUNK_BYTES + TAG_LEN + marker_len).contains(&len) {
            return Err(invalid("the bundle was changed or is damaged"));
        }
        self.frame.resize(len, 0);
        self.input
            .read_exact(&mut self.frame)
            .map_err(|_| invalid("the bundle is cut short"))?;
        let opened = self
            .key
            .open_in_place(
                nonce(&self.prefix, self.counter, last),
                Aad::from(&self.aad),
                &mut self.frame,
            )
            .map_err(|_| {
                invalid(if self.counter == 0 {
                    "the key or passphrase is wrong, or the bundle was changed"
                } else {
                    "the bundle was changed or is damaged"
                })
            })?
            .len();
        self.frame.truncate(opened);
        self.plain.clear();
        if self.compression {
            match self.frame[0] {
                0 => self.plain.extend_from_slice(&self.frame[1..]),
                1 => {
                    // One extra byte detects streams that expand beyond the frame limit.
                    self.plain.resize(CHUNK_BYTES + 1, 0);
                    self.decoder.reset(false);
                    let status = self
                        .decoder
                        .decompress(&self.frame[1..], &mut self.plain, FlushDecompress::Finish)
                        .map_err(|_| invalid("the bundle's compressed frame is malformed"))?;
                    let written = self.decoder.total_out() as usize;
                    if status != Status::StreamEnd
                        || written > CHUNK_BYTES
                        || self.decoder.total_in() as usize != self.frame.len() - 1
                    {
                        return Err(invalid("the bundle's compressed frame is malformed"));
                    }
                    self.plain.truncate(written);
                }
                _ => return Err(invalid("the bundle's frame encoding is unknown")),
            }
        } else {
            self.plain.extend_from_slice(&self.frame);
        }
        self.pos = 0;
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| invalid("the bundle is too large"))?;
        if last {
            self.done = true;
            let mut extra = [0u8; 1];
            if self.input.read(&mut extra)? != 0 {
                return Err(invalid("the bundle has data after its end"));
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for OpeningReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.plain.len() {
            if self.done {
                return Ok(0);
            }
            self.next_frame()?;
        }
        let n = out.len().min(self.plain.len() - self.pos);
        out[..n].copy_from_slice(&self.plain[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Writes entries into the encrypted stream, counting and hashing them for the trailer.
pub struct EntryWriter<W: Write> {
    out: W,
    entries: u64,
    bytes: u64,
    hash: Context,
    scratch: Vec<u8>,
}

impl<W: Write> EntryWriter<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            entries: 0,
            bytes: 0,
            hash: Context::new(&SHA256),
            scratch: vec![0; CHUNK_BYTES],
        }
    }

    fn path(&mut self, tag: u8, path: &str) -> io::Result<()> {
        check_path(path)?;
        self.out.write_all(&[tag])?;
        self.out.write_all(&(path.len() as u16).to_le_bytes())?;
        self.out.write_all(path.as_bytes())?;
        self.hash.update(&[tag]);
        self.hash.update(path.as_bytes());
        self.entries += 1;
        Ok(())
    }

    pub fn dir(&mut self, path: &str) -> io::Result<()> {
        self.path(ENTRY_DIR, path)
    }

    /// Writes a file of exactly `size` bytes read from `content`; a file that changed size
    /// while it was read fails the bundle.
    pub fn file(
        &mut self,
        path: &str,
        mode: u32,
        size: u64,
        content: &mut dyn Read,
    ) -> io::Result<()> {
        self.path(ENTRY_FILE, path)?;
        self.out.write_all(&mode.to_le_bytes())?;
        self.out.write_all(&size.to_le_bytes())?;
        let mut left = size;
        let buf = &mut self.scratch;
        while left > 0 {
            let want = buf.len().min(left as usize);
            let got = content.read(&mut buf[..want])?;
            if got == 0 {
                return Err(io::Error::other(format!(
                    "`{path}` changed while it was copied; try again"
                )));
            }
            self.out.write_all(&buf[..got])?;
            self.hash.update(&buf[..got]);
            left -= got as u64;
        }
        self.bytes += size;
        Ok(())
    }

    /// Ends the entries with the trailer and returns the stream.
    pub fn finish(mut self) -> io::Result<W> {
        let trailer = Trailer {
            entries: self.entries,
            bytes: self.bytes,
            sha256: hex::encode(self.hash.finish().as_ref()),
        };
        let raw = serde_json::to_vec(&trailer).map_err(io::Error::other)?;
        self.out.write_all(&[ENTRY_END])?;
        self.out.write_all(&(raw.len() as u32).to_le_bytes())?;
        self.out.write_all(&raw)?;
        Ok(self.out)
    }
}

impl<W: Write> EntryWriter<SealingWriter<W>> {
    pub(super) fn set_sensitive(&mut self, sensitive: bool) -> io::Result<()> {
        self.out.set_sensitive(sensitive)
    }
}

/// One entry read from a bundle; a file's bytes follow until [`EntryReader::copy_file`].
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    File { path: String, mode: u32, size: u64 },
    Dir { path: String },
}

/// Reads entries back and checks the trailer at the end.
pub struct EntryReader<R: Read> {
    input: R,
    entries: u64,
    bytes: u64,
    hash: Context,
    scratch: Vec<u8>,
    pending: u64,
}

impl<R: Read> EntryReader<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            entries: 0,
            bytes: 0,
            hash: Context::new(&SHA256),
            scratch: vec![0; CHUNK_BYTES],
            pending: 0,
        }
    }

    /// The next entry, or `None` after the trailer checked out.
    pub fn next_entry(&mut self) -> io::Result<Option<Entry>> {
        if self.pending > 0 {
            return Err(io::Error::other("a file's bytes were not read"));
        }
        let mut tag = [0u8; 1];
        self.input.read_exact(&mut tag)?;
        if tag[0] == ENTRY_END {
            let mut len = [0u8; 4];
            self.input.read_exact(&mut len)?;
            let len = u32::from_le_bytes(len);
            if len > 64 * 1024 {
                return Err(invalid("the bundle's trailer is malformed"));
            }
            let mut raw = vec![0u8; len as usize];
            self.input.read_exact(&mut raw)?;
            let trailer: Trailer = serde_json::from_slice(&raw)
                .map_err(|_| invalid("the bundle's trailer is malformed"))?;
            let expected = Trailer {
                entries: self.entries,
                bytes: self.bytes,
                sha256: hex::encode(self.hash.clone().finish().as_ref()),
            };
            if trailer != expected {
                return Err(invalid("the bundle's contents do not match its trailer"));
            }
            let mut extra = [0u8; 1];
            if self.input.read(&mut extra)? != 0 {
                return Err(invalid("the bundle has data after its trailer"));
            }
            return Ok(None);
        }
        if tag[0] != ENTRY_FILE && tag[0] != ENTRY_DIR {
            return Err(invalid(
                "the bundle has an entry this version does not read",
            ));
        }
        let mut len = [0u8; 2];
        self.input.read_exact(&mut len)?;
        let mut path = vec![0u8; u16::from_le_bytes(len) as usize];
        self.input.read_exact(&mut path)?;
        let path =
            String::from_utf8(path).map_err(|_| invalid("a path in the bundle is not UTF-8"))?;
        check_path(&path)?;
        self.hash.update(&tag);
        self.hash.update(path.as_bytes());
        self.entries += 1;
        if tag[0] == ENTRY_DIR {
            return Ok(Some(Entry::Dir { path }));
        }
        let mut mode = [0u8; 4];
        self.input.read_exact(&mut mode)?;
        let mut size = [0u8; 8];
        self.input.read_exact(&mut size)?;
        let size = u64::from_le_bytes(size);
        self.pending = size;
        Ok(Some(Entry::File {
            path,
            mode: u32::from_le_bytes(mode),
            size,
        }))
    }

    /// Copies the current file's bytes to `out`.
    pub fn copy_file(&mut self, out: &mut dyn Write) -> io::Result<()> {
        let buf = &mut self.scratch;
        while self.pending > 0 {
            let want = buf.len().min(self.pending as usize);
            self.input.read_exact(&mut buf[..want])?;
            self.hash.update(&buf[..want]);
            out.write_all(&buf[..want])?;
            self.pending -= want as u64;
            self.bytes += want as u64;
        }
        Ok(())
    }
}

/// A bundle path: relative, `/`-separated, without empty, `.` or `..` steps.
pub fn check_path(path: &str) -> io::Result<()> {
    let bad = path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path
            .split('/')
            .any(|step| step.is_empty() || step == "." || step == "..");
    if bad {
        return Err(invalid(format!(
            "the bundle names an unsafe path: {path:?}"
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
