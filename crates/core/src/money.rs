use crate::error::DomainError;

pub const MIN_AMOUNT: i64 = 1;
pub const MAX_AMOUNT: i64 = 999_999_999_999;

/// Validates that a transaction amount is within `1..=999_999_999_999`.
pub fn validate_amount(amount: i64) -> Result<i64, DomainError> {
    if (MIN_AMOUNT..=MAX_AMOUNT).contains(&amount) {
        Ok(amount)
    } else {
        Err(DomainError::InvalidAmount)
    }
}

/// Formats an integer with Indonesian thousand separators (`.`), e.g. `1250000` -> `"1.250.000"`.
pub fn format_thousands(amount: i64) -> String {
    let negative = amount < 0;
    let abs_val: u128 = if amount == i64::MIN {
        (i64::MAX as u128) + 1
    } else {
        amount.unsigned_abs() as u128
    };

    let digits = abs_val.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 + 1);
    if negative {
        out.push('-');
    }
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

/// Formats an integer Rupiah amount as `"Rp1.250.000"` or `"-Rp1.250.000"`.
pub fn format_rupiah(amount: i64) -> String {
    if amount < 0 {
        let abs_str = if amount == i64::MIN {
            format_thousands(i64::MAX) // unreachable in domain range, safe guard
        } else {
            format_thousands(-amount)
        };
        format!("-Rp{abs_str}")
    } else {
        format!("Rp{}", format_thousands(amount))
    }
}

/// Formats a signed transaction amount (`"-Rp25.000"` for expense, `"+Rp25.000"` for income).
pub fn format_signed_rupiah(kind: &str, amount: i64) -> String {
    let abs = amount.abs();
    if kind == "income" {
        format!("+Rp{}", format_thousands(abs))
    } else {
        format!("-Rp{}", format_thousands(abs))
    }
}

/// Parses a Rupiah display or raw string into an `i64` integer.
/// Accepts `"Rp1.250.000"`, `"-Rp50.000"`, `"1.250.000"`, `"1250000"`, `"Rp 25.000"`.
/// Rejects decimals (`","`), letters, empty input, or malformed thousand separators.
pub fn parse_rupiah(input: &str) -> Result<i64, DomainError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(DomainError::InvalidRupiahFormat(
            "input kosong".to_string(),
        ));
    }

    let mut rest = trimmed;
    let mut negative = false;

    if let Some(after_sign) = rest.strip_prefix('-') {
        negative = true;
        rest = after_sign.trim_start();
    } else if let Some(after_sign) = rest.strip_prefix('+') {
        rest = after_sign.trim_start();
    }

    if let Some(after_rp) = rest.strip_prefix("Rp").or_else(|| rest.strip_prefix("rp")).or_else(|| rest.strip_prefix("RP")) {
        rest = after_rp.trim_start();
    }

    if !negative {
        if let Some(after_sign) = rest.strip_prefix('-') {
            negative = true;
            rest = after_sign.trim_start();
        }
    }

    if rest.is_empty() || rest.contains(',') {
        return Err(DomainError::InvalidRupiahFormat(input.to_string()));
    }

    // If dots are used, validate either plain digits or valid dot-separated groups
    let cleaned: String = if rest.contains('.') {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
            return Err(DomainError::InvalidRupiahFormat(input.to_string()));
        }
        // First group 1..=3 digits, subsequent groups must be 3 digits
        if parts[0].len() > 3 || parts[1..].iter().any(|p| p.len() != 3) {
            return Err(DomainError::InvalidRupiahFormat(input.to_string()));
        }
        parts.concat()
    } else {
        if !rest.chars().all(|c| c.is_ascii_digit()) {
            return Err(DomainError::InvalidRupiahFormat(input.to_string()));
        }
        rest.to_string()
    };

    let parsed: i128 = cleaned
        .parse()
        .map_err(|_| DomainError::InvalidRupiahFormat(input.to_string()))?;

    let signed = if negative { -parsed } else { parsed };
    i64::try_from(signed).map_err(|_| DomainError::InvalidRupiahFormat(input.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_rupiah() {
        assert_eq!(format_rupiah(0), "Rp0");
        assert_eq!(format_rupiah(500), "Rp500");
        assert_eq!(format_rupiah(1_000), "Rp1.000");
        assert_eq!(format_rupiah(25_000), "Rp25.000");
        assert_eq!(format_rupiah(1_250_000), "Rp1.250.000");
        assert_eq!(format_rupiah(999_999_999_999), "Rp999.999.999.999");
        assert_eq!(format_rupiah(-1_250_000), "-Rp1.250.000");
    }

    #[test]
    fn test_format_signed_rupiah() {
        assert_eq!(format_signed_rupiah("expense", 25_000), "-Rp25.000");
        assert_eq!(format_signed_rupiah("income", 5_000_000), "+Rp5.000.000");
    }

    #[test]
    fn test_parse_rupiah_valid() {
        assert_eq!(parse_rupiah("Rp1.250.000").unwrap(), 1_250_000);
        assert_eq!(parse_rupiah("Rp 25.000").unwrap(), 25_000);
        assert_eq!(parse_rupiah("1.250.000").unwrap(), 1_250_000);
        assert_eq!(parse_rupiah("1250000").unwrap(), 1_250_000);
        assert_eq!(parse_rupiah("Rp0").unwrap(), 0);
        assert_eq!(parse_rupiah("-Rp50.000").unwrap(), -50_000);
        assert_eq!(parse_rupiah("Rp-50.000").unwrap(), -50_000);
    }

    #[test]
    fn test_parse_rupiah_invalid() {
        assert!(parse_rupiah("").is_err());
        assert!(parse_rupiah("Rp").is_err());
        assert!(parse_rupiah("Rp12,50").is_err());
        assert!(parse_rupiah("Rp12.50").is_err());
        assert!(parse_rupiah("Rpabc").is_err());
        assert!(parse_rupiah("1..000").is_err());
    }

    #[test]
    fn test_validate_amount() {
        assert!(validate_amount(0).is_err());
        assert!(validate_amount(-100).is_err());
        assert_eq!(validate_amount(1).unwrap(), 1);
        assert_eq!(validate_amount(25_000).unwrap(), 25_000);
        assert_eq!(validate_amount(999_999_999_999).unwrap(), 999_999_999_999);
        assert!(validate_amount(1_000_000_000_000).is_err());
    }
}
