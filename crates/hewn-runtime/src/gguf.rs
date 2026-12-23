//! Minimal GGUF header/metadata inspection for user-supplied local model imports.
//! Only reads metadata; never executes or loads weights. Unsupported or malformed files are
//! rejected before they are copied into the blob store.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use hewn_core::rewrite::PromptTemplate;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GgufInfo {
    pub version: u32,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub architecture: Option<String>,
    pub name: Option<String>,
    pub chat_template: Option<String>,
}

impl GgufInfo {
    /// Pick a prompt template for an imported model. ChatML and Llama 3 are the tested formats.
    pub fn prompt_template(&self) -> Option<PromptTemplate> {
        if let Some(template) = &self.chat_template {
            if template.contains("<|im_start|>") {
                return Some(PromptTemplate::ChatMl);
            }
            if template.contains("<|start_header_id|>") {
                return Some(PromptTemplate::Llama3);
            }
        }
        let arch = self.architecture.as_deref().unwrap_or("").to_ascii_lowercase();
        if arch.starts_with("qwen") || arch.starts_with("smollm") {
            return Some(PromptTemplate::ChatMl);
        }
        None
    }
}

const MAX_STRING_LEN: u64 = 8 * 1024 * 1024;
const MAX_DEPTH: u8 = 4;

struct Cursor {
    reader: BufReader<File>,
    len: u64,
    pos: u64,
}

impl Cursor {
    fn remaining(&self) -> u64 {
        self.len.saturating_sub(self.pos)
    }

    fn take(&mut self, n: u64) -> Result<Vec<u8>, String> {
        if n > self.remaining() {
            return Err("file ended inside GGUF metadata".into());
        }
        if n > 16 * 1024 * 1024 {
            return Err("GGUF metadata field is unreasonably large".into());
        }
        let mut buf = vec![0u8; n as usize];
        self.reader
            .read_exact(&mut buf)
            .map_err(|e| format!("truncated GGUF metadata: {e}"))?;
        self.pos += n;
        Ok(buf)
    }

    fn skip(&mut self, n: u64) -> Result<(), String> {
        if n > self.remaining() {
            return Err("file ended inside GGUF metadata".into());
        }
        let target = self.pos + n;
        // SeekFrom::Start needs absolute offset from file start; current pos tracks that.
        self.reader
            .seek(SeekFrom::Start(target))
            .map_err(|e| format!("cannot seek in GGUF metadata: {e}"))?;
        self.pos = target;
        Ok(())
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn string(&mut self) -> Result<String, String> {
        let len = self.u64()?;
        if len > MAX_STRING_LEN {
            return Err("GGUF string metadata is unreasonably long".into());
        }
        let bytes = self.take(len)?;
        String::from_utf8(bytes).map_err(|_| "GGUF string metadata is not valid UTF-8".into())
    }
}

fn scalar_size(value_type: u32) -> Option<u64> {
    match value_type {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4 | 5 | 6 => Some(4),
        10 | 11 | 12 => Some(8),
        _ => None,
    }
}

/// Skip a GGUF value. `want` is true for the few metadata keys we need as strings.
fn read_or_skip_value(cur: &mut Cursor, value_type: u32, want: bool) -> Result<Option<String>, String> {
    if value_type == 8 {
        // STRING
        if want {
            return Ok(Some(cur.string()?));
        }
        let len = cur.u64()?;
        if len > cur.remaining() {
            return Err("file ended inside GGUF string".into());
        }
        cur.skip(len)?;
        return Ok(None);
    }
    if value_type == 9 {
        // ARRAY
        if want {
            return Err("expected string metadata".into());
        }
        let elem_type = cur.u32()?;
        let count = cur.u64()?;
        if let Some(size) = scalar_size(elem_type) {
            let total = size
                .checked_mul(count)
                .ok_or_else(|| "GGUF array size overflow".to_string())?;
            if total > cur.remaining() {
                return Err("file ended inside GGUF array".into());
            }
            cur.skip(total)?;
            return Ok(None);
        }
        if count > cur.remaining() {
            return Err("file ended inside GGUF array".into());
        }
        match elem_type {
            8 => {
                for _ in 0..count {
                    let len = cur.u64()?;
                    if len > cur.remaining() {
                        return Err("file ended inside GGUF string array".into());
                    }
                    cur.skip(len)?;
                }
                return Ok(None);
            }
            9 => return Err("nested GGUF arrays are not supported".into()),
            _ => return Err(format!("unknown GGUF array element type {elem_type}")),
        }
    }
    let size = scalar_size(value_type)
        .ok_or_else(|| format!("unknown GGUF metadata value type {value_type}"))?;
    if want {
        return Err("expected string metadata".into());
    }
    cur.skip(size)?;
    Ok(None)
}

fn parse_with_cursor(cur: &mut Cursor) -> Result<GgufInfo, String> {
    let magic = cur.take(4)?;
    if magic != b"GGUF" {
        return Err("not a GGUF file (missing GGUF magic)".into());
    }
    let version = cur.u32()?;
    if !(2..=3).contains(&version) {
        return Err(format!("unsupported GGUF version {version}"));
    }
    let tensor_count = cur.u64()?;
    let metadata_count = cur.u64()?;
    // Each KV needs at least key length (8) + type (4) + minimum value; prevents huge loops.
    if metadata_count > cur.remaining() / 12 + 1 {
        return Err("GGUF metadata count exceeds file size".into());
    }
    let mut info = GgufInfo {
        version,
        tensor_count,
        metadata_count,
        architecture: None,
        name: None,
        chat_template: None,
    };
    for _ in 0..metadata_count {
        let key = cur.string()?;
        let value_type = cur.u32()?;
        let want = matches!(
            key.as_str(),
            "general.architecture" | "general.name" | "tokenizer.chat_template"
        );
        let value = read_or_skip_value(cur, value_type, want)?;
        if let Some(value) = value {
            match key.as_str() {
                "general.architecture" => info.architecture = Some(value),
                "general.name" => info.name = Some(value),
                "tokenizer.chat_template" => info.chat_template = Some(value),
                _ => {}
            }
        }
    }
    Ok(info)
}

pub fn inspect_gguf(path: &Path) -> Result<GgufInfo, String> {
    let file = File::open(path).map_err(|e| format!("cannot open model file: {e}"))?;
    let len = file
        .metadata()
        .map_err(|e| format!("cannot stat model file: {e}"))?
        .len();
    if len < 32 {
        return Err("model file is too small to be a GGUF model".into());
    }
    let reader = BufReader::with_capacity(128 * 1024, file);
    // Nested arrays are rejected by the value reader; MAX_DEPTH documents the intended bound.
    let _ = MAX_DEPTH;
    let mut cur = Cursor { reader, len, pos: 0 };
    parse_with_cursor(&mut cur)
}

/// Lightweight check for whisper.cpp `ggml` model files. Whisper models start with the
/// 0x67676d6c magic stored little-endian ("lmgg" bytes) and carry a large hyperparameter block.
pub fn validate_whisper_bin(path: &Path) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("cannot open model file: {e}"))?;
    let len = file
        .metadata()
        .map_err(|e| format!("cannot stat model file: {e}"))?
        .len();
    if len < 1024 * 1024 {
        return Err("speech model file is too small to be a whisper.cpp ggml model".into());
    }
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|e| format!("cannot read model header: {e}"))?;
    // Verified against the downloaded ggml-small-q5_1.bin: whisper.cpp's whisper/ggml model
    // magic is 0x67676d6c stored little-endian, i.e. the bytes "lmgg". The plain ASCII bytes
    // "ggml" are not a valid whisper.cpp model header and are rejected rather than guessed at.
    if &magic == b"lmgg" {
        return Ok(());
    }
    Err("speech imports must be whisper.cpp ggml (.bin) models with the lmgg magic header".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "hewn-gguf-{name}-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn gguf_string(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn proper_gguf(arch: &str, template: Option<&str>) -> Vec<u8> {
        let mut kvs: Vec<(String, u32, Vec<u8>)> = Vec::new();
        let mut arch_v = Vec::new();
        gguf_string(&mut arch_v, arch);
        kvs.push(("general.architecture".into(), 8, arch_v));
        // array of strings
        let mut arr = Vec::new();
        arr.extend_from_slice(&8u32.to_le_bytes());
        arr.extend_from_slice(&2u64.to_le_bytes());
        gguf_string(&mut arr, "a");
        gguf_string(&mut arr, "b");
        kvs.push(("tokenizer.ggml.tokens".into(), 9, arr));
        // numeric scalar
        kvs.push(("general.file_type".into(), 4, 7u32.to_le_bytes().to_vec()));
        if let Some(t) = template {
            let mut v = Vec::new();
            gguf_string(&mut v, t);
            kvs.push(("tokenizer.chat_template".into(), 8, v));
        }
        let mut b = Vec::new();
        b.extend_from_slice(b"GGUF");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&1234u64.to_le_bytes());
        b.extend_from_slice(&(kvs.len() as u64).to_le_bytes());
        for (key, ty, val) in kvs {
            gguf_string(&mut b, &key);
            b.extend_from_slice(&ty.to_le_bytes());
            b.extend_from_slice(&val);
        }
        // Simulated tensor data, never read by the header inspector.
        b.extend_from_slice(&[0u8; 4096]);
        b
    }

    #[test]
    fn parses_chatml_and_llama3_metadata_and_skips_arrays() {
        let p = write_temp("chatml", &proper_gguf("qwen2", Some("<|im_start|>system\n{{ x }}<|im_end|>")));
        let info = inspect_gguf(&p).unwrap();
        assert_eq!(info.architecture.as_deref(), Some("qwen2"));
        assert_eq!(info.tensor_count, 1234);
        assert_eq!(info.prompt_template(), Some(PromptTemplate::ChatMl));
        let _ = std::fs::remove_file(p);

        let p = write_temp("llama3", &proper_gguf("llama", Some("<|start_header_id|>system<|end_header_id|>")));
        let info = inspect_gguf(&p).unwrap();
        assert_eq!(info.prompt_template(), Some(PromptTemplate::Llama3));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn rejects_wrong_magic_truncated_and_unsupported_template() {
        let p = write_temp("bad-magic", b"not a model at all................................");
        assert!(inspect_gguf(&p).unwrap_err().contains("GGUF"));
        let _ = std::fs::remove_file(p);

        let mut data = proper_gguf("llama", None);
        data.truncate(70);
        let p = write_temp("truncated", &data);
        assert!(inspect_gguf(&p).is_err());
        let _ = std::fs::remove_file(p);

        let p = write_temp("unsupported", &proper_gguf("mystery", Some("plain text without chat markers")));
        let info = inspect_gguf(&p).unwrap();
        assert_eq!(info.prompt_template(), None);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn whisper_magic_check() {
        let p = write_temp("whisper-small", &[b"lmgg".as_slice(), &vec![0u8; 2 * 1024 * 1024]].concat());
        assert!(validate_whisper_bin(&p).is_ok());
        let bad = write_temp("whisper-bad", &vec![0u8; 2 * 1024 * 1024]);
        assert!(validate_whisper_bin(&bad).is_err());
        // Big-endian ASCII "ggml" is not the verified whisper.cpp header.
        let wrong_magic = write_temp("whisper-wrong-magic", &[b"ggml".as_slice(), &vec![0u8; 2 * 1024 * 1024]].concat());
        assert!(validate_whisper_bin(&wrong_magic).is_err());
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_file(bad);
        let _ = std::fs::remove_file(wrong_magic);
    }
}
