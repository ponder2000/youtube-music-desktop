use std::cell::Cell;

use url::Url;

use crate::model::{Decision, NavigationKind, Policy, valid_web_navigation};

pub(super) struct SignInTrace(Cell<bool>);

impl SignInTrace {
    pub(super) fn new(active: bool) -> Self {
        Self(Cell::new(active))
    }

    pub(super) fn check(
        &self,
        stage: &str,
        kind: NavigationKind,
        target: Option<&str>,
        normal: Decision,
        safe_to_display: bool,
    ) -> Decision {
        if !self.0.get() || kind == NavigationKind::Subframe {
            return normal;
        }
        let origin = target.and_then(first_party_url);
        let relaxed =
            safe_to_display && matches!(kind, NavigationKind::MainFrame { .. }) && origin.is_some();
        let effective = if relaxed {
            Decision::Allow
        } else {
            Decision::Block
        };
        let verdict = |decision: &Decision| match decision {
            Decision::Allow => "allow",
            Decision::Block => "block",
            Decision::OpenExternal(_) => "external",
        };
        let (host, route) = origin
            .as_ref()
            .map_or(("not first-party", "redacted"), |url| {
                (url.host_str().unwrap_or_default(), route_label(url.path()))
            });
        println!(
            "sign-in trace: {stage} {kind:?} host={host} route={route} normal={} actual={}",
            verdict(&normal),
            verdict(&effective),
        );
        effective
    }

    pub(super) fn committed(&self, policy: &Policy, url: Option<&Url>) {
        if !self.0.get() {
            return;
        }
        if let Some(url) = url {
            println!(
                "sign-in trace: commit host={} route={}",
                url.host_str().unwrap_or_default(),
                route_label(url.path())
            );
        }
        if url
            .is_some_and(|url| policy.is_site(url) && !matches!(url.path(), "/signin" | "/signin/"))
        {
            self.0.set(false);
            println!("sign-in trace: returned to Music; normal navigation policy restored");
        }
    }

    pub(super) fn failure(&self, failure: crate::model::Failure, code: isize) {
        if self.0.get() {
            println!("sign-in trace: navigation failed kind={failure:?} code={code}");
        }
    }
}

fn first_party_url(target: &str) -> Option<Url> {
    let url = Url::parse(target).ok()?;
    let host = url.host_str()?;
    (target.trim() == target
        && !target.chars().any(char::is_control)
        && valid_web_navigation(target, &url)
        && url.scheme() == "https"
        && url.port().is_none()
        && (matches!(host, "google.com" | "youtube.com")
            || host.ends_with(".google.com")
            || host.ends_with(".youtube.com")))
    .then_some(url)
}

fn route_label(path: &str) -> &'static str {
    // Never print raw paths: even a path segment can carry account state.
    match path {
        "/" => "/",
        "/signin" | "/signin/" => "/signin",
        "/ServiceLogin" => "/ServiceLogin",
        "/accounts/SetSID" => "/accounts/SetSID",
        "/accounts/CheckConnection" => "/accounts/CheckConnection",
        "/v3/signin/identifier" => "/v3/signin/identifier",
        _ if path.starts_with("/v3/signin/challenge/") => "/v3/signin/challenge/…",
        _ => "unlisted",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_relaxes_first_party_https_only_until_music_returns() {
        let trace = SignInTrace::new(true);
        let kind = NavigationKind::MainFrame { user_link: false };
        let target = Some("https://accounts.youtube.com/accounts/SetSID?token=private");
        assert_eq!(
            trace.check("action", kind, target, Decision::Block, true),
            Decision::Allow
        );
        assert_eq!(
            trace.check("response", kind, target, Decision::Block, false),
            Decision::Block
        );
        assert_eq!(
            trace.check(
                "action",
                NavigationKind::Popup,
                target,
                Decision::Block,
                true
            ),
            Decision::Block
        );
        for unsafe_target in [
            "https://accounts.google.com.example.org/signin",
            "http://accounts.google.com/signin",
            "https://accounts.google.com:444/signin",
            "https://user@accounts.google.com/signin",
        ] {
            assert!(first_party_url(unsafe_target).is_none());
        }
        assert_eq!(
            route_label("/v3/signin/challenge/private"),
            "/v3/signin/challenge/…"
        );
        assert_eq!(route_label("/unknown/private"), "unlisted");
        let policy = Policy::production();
        trace.committed(&policy, Some(policy.home()));
        assert_eq!(
            trace.check("action", kind, target, Decision::Block, true),
            Decision::Block
        );
    }
}
