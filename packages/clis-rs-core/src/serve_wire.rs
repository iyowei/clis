//! Shared overflow-proof binary+JSON stdio RPC wire framing for persistent CLI servers
//! (`msh serve` and `mech serve`).
//!
//! Frame layout (both directions):
//!   `[meta_len: u32 LE][meta_json: utf-8][blob_0][blob_1]...`
//!   `meta_len == 0` signals clean EOF shutdown.

use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Read, Write};

pub const DEFAULT_RPC_BUF_CAP: usize = 256 * 1024;
pub const MAX_META_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_BLOBS_TOTAL_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_BLOB_COUNT: usize = 64;

#[derive(Debug, Deserialize)]
pub struct WireRequest {
    pub op: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub blobs: Vec<usize>,
}

pub fn write_wire_response<W: Write>(
    writer: &mut W,
    meta: &Value,
    blobs: &[Vec<u8>],
) -> Result<(), String> {
    let meta_bytes = serde_json::to_vec(meta).map_err(|e| format!("serialize response: {e}"))?;
    let len_u32 =
        u32::try_from(meta_bytes.len()).map_err(|_| "response metadata exceeds u32".to_string())?;
    writer
        .write_all(&len_u32.to_le_bytes())
        .and_then(|()| writer.write_all(&meta_bytes))
        .map_err(|e| format!("write response header: {e}"))?;
    for b in blobs {
        writer
            .write_all(b)
            .map_err(|e| format!("write response blob: {e}"))?;
    }
    writer.flush().map_err(|e| format!("flush response: {e}"))
}

pub type WireFrame = (WireRequest, Vec<Vec<u8>>);

/// Read one framed RPC request with overflow-proof blob cap and fail-closed framing.
/// Returns `Ok(None)` on clean EOF or `meta_len == 0`.
pub fn read_wire_request<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> Result<Option<WireFrame>, String> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("read frame length: {e}")),
    }
    let meta_len = u32::from_le_bytes(len_buf) as usize;
    if meta_len == 0 {
        return Ok(None);
    }
    if meta_len > MAX_META_BYTES {
        let err = json!({"ok": false, "error": format!("meta_len {meta_len} exceeds limit"), "blobs": []});
        let _ = write_wire_response(writer, &err, &[]);
        return Err("frame metadata limit exceeded".to_string());
    }
    let mut meta_buf = vec![0u8; meta_len];
    reader
        .read_exact(&mut meta_buf)
        .map_err(|e| format!("read frame metadata: {e}"))?;
    let req: WireRequest = match serde_json::from_slice(&meta_buf) {
        Ok(r) => r,
        Err(e) => {
            // Close session so client-streamed blobs are never parsed as a frame header.
            let err =
                json!({"ok": false, "error": format!("invalid request JSON: {e}"), "blobs": []});
            let _ = write_wire_response(writer, &err, &[]);
            return Err(format!("invalid request JSON: {e}"));
        }
    };
    if req.blobs.len() > MAX_BLOB_COUNT {
        let err = json!({
            "ok": false,
            "error": format!("blob count {} exceeds limit {MAX_BLOB_COUNT}", req.blobs.len()),
            "blobs": []
        });
        let _ = write_wire_response(writer, &err, &[]);
        return Err("blob count limit exceeded".to_string());
    }
    let Some(total_blobs) = req
        .blobs
        .iter()
        .copied()
        .try_fold(0usize, usize::checked_add)
    else {
        let err = json!({"ok": false, "error": "total blob size overflow", "blobs": []});
        let _ = write_wire_response(writer, &err, &[]);
        return Err("blob size overflow".to_string());
    };
    if total_blobs > MAX_BLOBS_TOTAL_BYTES {
        let err = json!({"ok": false, "error": format!("total blob size {total_blobs} exceeds limit"), "blobs": []});
        let _ = write_wire_response(writer, &err, &[]);
        return Err("blob size limit exceeded".to_string());
    }
    let mut blobs = Vec::with_capacity(req.blobs.len());
    for sz in &req.blobs {
        let mut b = vec![0u8; *sz];
        reader
            .read_exact(&mut b)
            .map_err(|e| format!("read frame blob: {e}"))?;
        blobs.push(b);
    }
    Ok(Some((req, blobs)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rejects_blob_size_overflow_and_bad_json_without_desync() {
        let bad = br#"{"op":"ping","blobs":[18446744073709551615,1]}"#;
        let mut frame = (bad.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(bad);
        let mut out = Vec::new();
        let res = read_wire_request(&mut Cursor::new(frame), &mut out);
        assert!(res.is_err());

        let invalid = b"{not json";
        let mut frame2 = (invalid.len() as u32).to_le_bytes().to_vec();
        frame2.extend_from_slice(invalid);
        let mut out2 = Vec::new();
        assert!(read_wire_request(&mut Cursor::new(frame2), &mut out2).is_err());
    }
}
