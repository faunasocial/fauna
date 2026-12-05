//! The one pacing rule for a nest's `429 Too Many Requests` on the HTTP byte
//! plane — every client call that meets the nest's request-rate governor is
//! paced and retried by it, never surfaced at the first `429`.
//!
//! The nest meters every source off loopback against a per-IP governor (a
//! bare `429`, no body); a remote client is keyed on its real address, so a
//! burst a client legitimately makes — the chunk checks and uploads of an
//! archive import naming hundreds of pictures — outruns it. Before this rule
//! the first `429` failed the call, and the import stopped "after an error"
//! halfway through. The governor refills within a second, so a short paced
//! retry is all a burst needs; a nest that keeps answering `429` is
//! surfaced after [`MAX_ATTEMPTS`], never retried in a loop.
//!
//! Two send paths follow it: [`crate::content::ReqwestNestContentApi`]'s and
//! the sync engine's `SyncClient::send`. Each sleeps on its own runtime; this
//! module only decides whether and how long.

use std::time::Duration;

/// How many times one call is sent before a `429` is surfaced — the first
/// send included. With [`FIRST_PAUSE`] doubling to [`MAX_PAUSE`] the paced
/// retries span about 7.75 s, several refills of the nest's governor.
pub const MAX_ATTEMPTS: u32 = 6;

/// The pause before the first retry when the nest names none.
pub const FIRST_PAUSE: Duration = Duration::from_millis(250);

/// The longest pause before one retry, a `Retry-After` the nest names
/// included: a client never parks a call longer on the nest's word.
pub const MAX_PAUSE: Duration = Duration::from_secs(4);

/// After the `attempt`-th send (1-based) answered `status`, how long to pause
/// before sending again — `None` when the answer is not a `429` or the
/// attempts are spent, so the caller surfaces the response as it is.
/// `retry_after` is the response's `Retry-After` header, honoured when it
/// names whole seconds (capped at [`MAX_PAUSE`]); otherwise the pause doubles
/// from [`FIRST_PAUSE`].
pub fn pause_after(
    status: reqwest::StatusCode,
    retry_after: Option<&reqwest::header::HeaderValue>,
    attempt: u32,
) -> Option<Duration> {
    if status != reqwest::StatusCode::TOO_MANY_REQUESTS || attempt >= MAX_ATTEMPTS {
        return None;
    }
    let named = retry_after
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let doubled = FIRST_PAUSE.saturating_mul(1 << attempt.saturating_sub(1).min(16));
    Some(named.unwrap_or(doubled).min(MAX_PAUSE))
}

/// [`pause_after`] read off a response.
pub fn pause_after_response(resp: &reqwest::Response, attempt: u32) -> Option<Duration> {
    pause_after(
        resp.status(),
        resp.headers().get(reqwest::header::RETRY_AFTER),
        attempt,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;
    use reqwest::header::HeaderValue;

    #[test]
    fn only_a_429_is_paced() {
        assert_eq!(pause_after(StatusCode::OK, None, 1), None);
        assert_eq!(pause_after(StatusCode::SERVICE_UNAVAILABLE, None, 1), None);
        assert_eq!(pause_after(StatusCode::UNAUTHORIZED, None, 1), None);
    }

    #[test]
    fn the_pause_doubles_from_the_first_to_the_cap() {
        let p = |a| pause_after(StatusCode::TOO_MANY_REQUESTS, None, a).unwrap();
        assert_eq!(p(1), Duration::from_millis(250));
        assert_eq!(p(2), Duration::from_millis(500));
        assert_eq!(p(3), Duration::from_secs(1));
        assert_eq!(p(4), Duration::from_secs(2));
        assert_eq!(p(5), MAX_PAUSE);
    }

    #[test]
    fn the_attempts_are_bounded() {
        assert_eq!(
            pause_after(StatusCode::TOO_MANY_REQUESTS, None, MAX_ATTEMPTS),
            None
        );
    }

    #[test]
    fn a_named_retry_after_is_honoured_and_capped() {
        let zero = HeaderValue::from_static("0");
        let two = HeaderValue::from_static("2");
        let hour = HeaderValue::from_static("3600");
        let date = HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT");
        let p = |v| pause_after(StatusCode::TOO_MANY_REQUESTS, Some(v), 1).unwrap();
        assert_eq!(p(&zero), Duration::ZERO);
        assert_eq!(p(&two), Duration::from_secs(2));
        assert_eq!(p(&hour), MAX_PAUSE);
        // An HTTP-date is not read: the doubling pause stands in.
        assert_eq!(p(&date), FIRST_PAUSE);
    }
}
