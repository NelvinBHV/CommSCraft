//! Following a transfer (REFER) of the other side of a call: whom to connect to without asking.

/// Issue #67: a transfer is followed without asking only to a SIP address (no phone number) in
/// the user's own SIP domain. Issue #70: the user part must contain a letter – a numeric user
/// (`sip:900123@…`) may be a phone number in the server's dial plan.
pub fn auto_follow(target: &str, own_aor: &str) -> bool {
    let domain = |u: &str| {
        u.split_once('@').map(|(_, d)| {
            d.split([';', '?', '>', ':'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        })
    };
    let lower = target.to_ascii_lowercase();
    let user = lower
        .trim_start_matches("sip:")
        .split('@')
        .next()
        .unwrap_or("");
    lower.starts_with("sip:")
        && user.chars().any(|c| c.is_ascii_alphabetic())
        && !lower.contains(";user=phone")
        && !lower.trim_start_matches("sip:").starts_with('+')
        && domain(target).is_some()
        && domain(target) == domain(own_aor)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #67: only own-domain SIP targets are followed without asking.
    #[test]
    fn transfer_auto_follow() {
        let me = "sip:alice@contoso.com";
        assert!(auto_follow("sip:bob@contoso.com", me));
        assert!(auto_follow(
            "sip:bob@CONTOSO.com;opaque=user:epid:x;gruu",
            me
        ));
        assert!(!auto_follow("sip:+4940123456@contoso.com;user=phone", me));
        assert!(!auto_follow("sip:+4940123456@contoso.com", me));
        assert!(!auto_follow("sip:eve@fabrikam.com", me));
        assert!(!auto_follow("sip:eve@contoso.com.evil.example", me));
        assert!(!auto_follow("tel:+4940123456", me));
        // Issue #70: numeric users may be dial-plan numbers.
        assert!(!auto_follow("sip:900123@contoso.com", me));
        assert!(!auto_follow("sip:0049-40-123@contoso.com", me));
        assert!(auto_follow("sip:room42@contoso.com", me));
    }
}
