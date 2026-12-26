//! When the background check may show its popup. It is a new process every hour, so what was shown is kept in a file.
use std::time::Duration;

/// "Not now" on a new version: asked again after this long.
pub const AGAIN: Duration = Duration::from_secs(24 * 3600);

/// `shown`: the version of the last popup somebody saw and how long ago. `again`: None = once per version is enough.
pub fn due(shown: Option<(&str, Duration)>, version: &str, again: Option<Duration>) -> bool {
    shown.is_none_or(|(v, age)| v.trim() != version || again.is_some_and(|a| age >= a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_is_shown_once_per_version_and_repeated_only_when_asked() {
        let hour = Duration::from_secs(3600);
        assert!(due(None, "v1.0.0", None), "never shown, or a game was in front");
        assert!(!due(Some(("v1.0.0\n", hour)), "v1.0.0", Some(AGAIN)));
        assert!(due(Some(("v1.0.0", AGAIN)), "v1.0.0", Some(AGAIN)));
        assert!(!due(Some(("v1.0.0", AGAIN * 9)), "v1.0.0", None));
        assert!(due(Some(("v1.0.0", hour)), "v1.0.1", None));
    }
}
