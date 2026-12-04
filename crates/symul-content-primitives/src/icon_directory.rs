//! Structural preflight for already-buffered ICO data; no decoding or I/O.

/// Returns the bytes after a nonempty ICO directory within the supplied cap.
/// This does not validate frame offsets, frame sizes, payloads or decode costs.
/// A caller that reads a stream must enforce the cap before buffering it.
pub fn payload_after_directory(bytes: &[u8], max_bytes: usize) -> Option<&[u8]> {
    if bytes.len() > max_bytes || !bytes.starts_with(b"\0\0\x01\0") {
        return None;
    }

    let count = usize::from(u16::from_le_bytes([*bytes.get(4)?, *bytes.get(5)?]));
    if count == 0 {
        return None;
    }
    let directory_end = count.checked_mul(16)?.checked_add(6)?;
    let payload = bytes.get(directory_end..)?;
    (!payload.is_empty()).then_some(payload)
}
