use super::*;

#[test]
fn base64_matches_the_rfc() {
    for (input, out) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64(input.as_bytes()), out);
        assert_eq!(decode_base64(out).unwrap(), input.as_bytes());
    }
    let bytes: Vec<u8> = (0..=255).collect();
    assert_eq!(decode_base64(&base64(&bytes)).unwrap(), bytes);
    assert_eq!(decode_base64("Zm9vYg").unwrap(), b"foob");
    for bad in ["Z", "Zm9v!", "Zm 9v"] {
        assert!(decode_base64(bad).is_none(), "{bad}");
    }
}
