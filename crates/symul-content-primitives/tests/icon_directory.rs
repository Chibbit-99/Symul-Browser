use symul_content_primitives::icon_directory::payload_after_directory;

#[test]
fn payload_requires_a_complete_nonempty_directory_within_budget() {
    let mut bytes = [0; 23];
    bytes[2] = 1;
    bytes[4] = 1;
    bytes[22] = 77;
    let payload = payload_after_directory(&bytes, bytes.len());
    assert_eq!(payload, Some(&bytes[22..]));
    assert_eq!(payload_after_directory(&bytes, bytes.len() - 1), None);
    assert_eq!(payload_after_directory(&bytes[..22], bytes.len()), None);
    assert_eq!(payload_after_directory(&bytes[..20], bytes.len()), None);
}

#[test]
fn malformed_counters_headers_and_short_buffers_are_rejected() {
    let mut bytes = [0; 40];
    bytes[2] = 1;
    assert_eq!(payload_after_directory(&bytes, 40), None);
    bytes[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(payload_after_directory(&bytes, 40), None);
    assert_eq!(payload_after_directory(&bytes[..4], 40), None);
    bytes[2] = 2;
    bytes[4] = 1;
    bytes[5] = 0;
    assert_eq!(payload_after_directory(&bytes, 40), None);
}
