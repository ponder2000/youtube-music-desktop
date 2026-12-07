use std::cell::Cell;

use url::Url;

use crate::model::{
    Decision, NavigationKind, Policy, is_google_com, is_regional_google_account,
    valid_web_navigation,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AccountTrace {
    Off,
    Isolated,
    Observe,
}

pub(super) struct SignInTrace(Cell<AccountTrace>);

impl SignInTrace {
    pub(super) fn new(mode: AccountTrace) -> Self {
        Self(Cell::new(mode))
    }

    pub(super) fn check(
        &self,
        stage: &str,
        kind: NavigationKind,
        target: Option<&str>,
        normal: Decision,
        safe_to_display: bool,
    ) -> Decision {
        let mode = self.0.get();
        if mode == AccountTrace::Off || kind == NavigationKind::Subframe {
            return normal;
        }
        let origin = target.ok_or("missing-url").and_then(first_party_url);
        let relaxed =
            safe_to_display && matches!(kind, NavigationKind::MainFrame { .. }) && origin.is_ok();
        let effective = match mode {
            AccountTrace::Isolated if relaxed => Decision::Allow,
            AccountTrace::Isolated => Decision::Block,
            _ => normal.clone(),
        };
        let verdict = |decision: &Decision| match decision {
            Decision::Allow => "allow",
            Decision::Block => "block",
            Decision::OpenExternal(_) => "external",
        };
        let outcome = origin
            .as_ref()
            .err()
            .copied()
            .unwrap_or("first-party-https");
        let (host, route) = origin.as_ref().map_or(("redacted", "redacted"), |url| {
            (url.host_str().unwrap_or_default(), route_label(url.path()))
        });
        let regional = (outcome == "external-https")
            .then(|| target.and_then(regional_account_host))
            .flatten();
        let host = regional.as_deref().unwrap_or(host);
        println!(
            "sign-in trace: {stage} {kind:?} host={host} route={route} class={outcome} normal={} actual={}",
            verdict(&normal),
            verdict(&effective),
        );
        effective
    }

    pub(super) fn committed(&self, policy: &Policy, url: Option<&Url>) {
        if self.0.get() == AccountTrace::Off {
            return;
        }
        if let Some(url) = url {
            println!(
                "sign-in trace: commit host={} route={}",
                url.host_str().unwrap_or_default(),
                route_label(url.path())
            );
        }
        if self.0.get() == AccountTrace::Isolated
            && url.is_some_and(|url| {
                policy.is_site(url) && !matches!(url.path(), "/signin" | "/signin/")
            })
        {
            self.0.set(AccountTrace::Off);
            println!("sign-in trace: returned to Music; normal navigation policy restored");
        }
    }

    pub(super) fn failure(&self, failure: crate::model::Failure, code: isize) {
        if self.0.get() != AccountTrace::Off {
            println!("sign-in trace: navigation failed kind={failure:?} code={code}");
        }
    }
}

fn first_party_url(target: &str) -> Result<Url, &'static str> {
    if target.trim() != target || target.chars().any(char::is_control) {
        return Err("whitespace-or-control");
    }
    let url = Url::parse(target).map_err(|_| "unparseable-url")?;
    if url.scheme() != "https" {
        return Err(match url.scheme() {
            "http" => "plain-http",
            "about" => "about-url",
            "blob" => "blob-url",
            "data" => "data-url",
            _ => "other-scheme",
        });
    }
    if !valid_web_navigation(target, &url) {
        return Err("invalid-authority");
    }
    if url.port().is_some() {
        return Err("nonstandard-port");
    }
    let host = url.host_str().ok_or("missing-host")?;
    if host.ends_with('.') {
        return Err("trailing-dot");
    }
    if is_google_com(host)
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
        || (is_regional_google_account(host) && url.path() == "/accounts/SetSID")
    {
        Ok(url)
    } else {
        Err("external-https")
    }
}

fn regional_account_host(target: &str) -> Option<String> {
    let url = Url::parse(target).ok()?;
    url.host_str()
        .filter(|host| is_regional_google_account(host))
        .map(str::to_owned)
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
        let trace = SignInTrace::new(AccountTrace::Isolated);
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
            assert!(first_party_url(unsafe_target).is_err());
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

    #[test]
    fn passive_trace_never_relaxes_a_decision_and_classifies_redacted_targets() {
        let trace = SignInTrace::new(AccountTrace::Observe);
        let target = "https://accounts.google.co.in/accounts/SetSID?state=private";
        let kind = NavigationKind::MainFrame { user_link: false };
        assert_eq!(
            trace.check("action", kind, Some(target), Decision::Block, true),
            Decision::Block
        );
        assert!(first_party_url(target).is_ok());
        assert_eq!(
            first_party_url("https://accounts.google.co.in/something-else"),
            Err("external-https")
        );
        assert_eq!(
            regional_account_host(target).as_deref(),
            Some("accounts.google.co.in")
        );
        assert_eq!(first_party_url("about:blank"), Err("about-url"));
    }
}
