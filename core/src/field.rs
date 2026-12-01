pub const R_NA_REAL: f64 = f64::from_bits(0x7FF00000000007A2);
pub const R_NA_INTEGER: i32 = i32::MIN;

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

pub(crate) fn trim(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if !is_space(*first) { break; }
        s = rest;
    }
    while let [rest @ .., last] = s {
        if !is_space(*last) { break; }
        s = rest;
    }
    s
}

pub(crate) fn is_na(field: &[u8], tokens: &[Vec<u8>]) -> bool {
    tokens.iter().any(|t| t == field)
}

fn parse<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
    std::str::from_utf8(s).ok()?.parse().ok()
}

pub(crate) fn parse_i32(s: &[u8]) -> Option<i32> { parse(s) }
pub(crate) fn parse_i64(s: &[u8]) -> Option<i64> { parse(s) }
pub(crate) fn parse_f64(s: &[u8]) -> Option<f64> { parse(s) }

/// True division by 10^d, matching Python's `/ 10**d`.
pub(crate) fn apply_decimals(v: f64, d: u32) -> f64 {
    v / (10_i64.pow(d) as f64)
}

pub fn decode_latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn trims_isspace_both_ends() { assert_eq!(trim(b" \t12\r"), b"12"); assert_eq!(trim(b"   "), b""); }
    #[test] fn na_token_match_is_exact() { let t = vec![b"NA".to_vec(), b"".to_vec()]; assert!(is_na(b"NA", &t)); assert!(is_na(b"", &t)); assert!(!is_na(b"NAN", &t)); }
    #[test] fn parse_ints_accept_sign_and_leading_zeros() {
        assert_eq!(parse_i64(b"+0012"), Some(12)); assert_eq!(parse_i64(b"-5"), Some(-5)); assert_eq!(parse_i64(b"1.5"), None);
        assert_eq!(parse_i32(b"0042"), Some(42)); assert_eq!(parse_i32(b"99999999999"), None);
    }
    #[test] fn parse_f64_accepts_decimal_and_exponent() { assert_eq!(parse_f64(b"1.5"), Some(1.5)); assert_eq!(parse_f64(b"1e3"), Some(1000.0)); assert_eq!(parse_f64(b"abc"), None); }
    #[test] fn implied_decimals_match_python_true_divide() { assert_eq!(apply_decimals(12345.0, 2), 123.45); assert_eq!(apply_decimals(166257570.0, 4), 16625.757); assert_eq!(apply_decimals(7.0, 0), 7.0); }
    #[test] fn r_na_constants_have_r_bit_patterns() { assert_eq!(R_NA_REAL.to_bits(), 0x7FF00000000007A2); assert_eq!(R_NA_INTEGER, i32::MIN); }
    #[test] fn latin1_maps_bytes_to_same_code_points() { assert_eq!(decode_latin1(b"caf\xe9"), "café"); assert_eq!(decode_latin1(b"\x80"), "\u{80}"); }
}
