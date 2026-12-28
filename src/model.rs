use url::Url;

pub const HOME: &str = "https://music.youtube.com/";
pub const SIGN_IN: &str =
    "https://music.youtube.com/signin?next=https%3A%2F%2Fmusic.youtube.com%2F";
pub type NavigationId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationKind {
    MainFrame { user_link: bool },
    Subframe,
    Popup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Block,
    OpenExternal(Url),
}

#[derive(Clone)]
pub struct Policy {
    home: Url,
}

impl Policy {
    pub fn production() -> Self {
        Self {
            home: Url::parse(HOME).expect("Music Home is a valid URL"),
        }
    }

    #[cfg(feature = "fixture")]
    pub fn fixture(home: Url) -> Result<Self, &'static str> {
        if home.scheme() != "http"
            || home.host_str() != Some("127.0.0.1")
            || home.port().is_none()
            || !has_no_credentials(&home)
        {
            return Err("fixture Home requires an HTTP loopback URL with an explicit port");
        }
        Ok(Self { home })
    }

    pub fn home(&self) -> &Url {
        &self.home
    }

    pub fn decide(&self, target: &str, kind: NavigationKind) -> Decision {
        self.decide_in_sign_in(target, kind, false)
    }

    pub(crate) fn decide_in_sign_in(
        &self,
        target: &str,
        kind: NavigationKind,
        signing_in: bool,
    ) -> Decision {
        if target.trim() != target || target.chars().any(char::is_control) {
            return Decision::Block;
        }

        let Ok(url) = Url::parse(target) else {
            return Decision::Block;
        };
        if kind == NavigationKind::Subframe
            && (matches!(url.scheme(), "blob" | "data")
                || matches!(target, "about:blank" | "about:srcdoc"))
        {
            return Decision::Allow;
        }
        if !valid_web_navigation(target, &url) {
            return Decision::Block;
        }
        if kind == NavigationKind::Subframe {
            return Decision::Allow;
        }
        if kind == NavigationKind::Popup {
            return Decision::Block;
        }
        if self.is_site(&url) {
            return Decision::Allow;
        }

        let host = url.host_str().unwrap_or_default();
        let bare_host = host.trim_end_matches('.');
        let standard_https = self.home.scheme() == "https"
            && url.scheme() == "https"
            && url.port().is_none()
            && host == bare_host;
        if signing_in && is_youtube_com(bare_host) {
            return if standard_https {
                Decision::Allow
            } else {
                Decision::Block
            };
        }
        if bare_host == "accounts.youtube.com" || is_regional_google_account(bare_host) {
            return if signing_in
                && standard_https
                && kind == (NavigationKind::MainFrame { user_link: false })
                && url.path() == "/accounts/SetSID"
            {
                Decision::Allow
            } else {
                Decision::Block
            };
        }
        if bare_host == "www.youtube.com" && url.path() == "/signin" {
            return if standard_https
                && kind == (NavigationKind::MainFrame { user_link: false })
                && url
                    .query_pairs()
                    .any(|(key, value)| key == "action_handle_signin" && value == "true")
            {
                Decision::Allow
            } else {
                Decision::Block
            };
        }
        let first_party = is_google_com(bare_host)
            || matches!(bare_host, "music.youtube.com" | "consent.youtube.com");
        if first_party {
            return if standard_https {
                Decision::Allow
            } else {
                Decision::Block
            };
        }
        if kind == (NavigationKind::MainFrame { user_link: true }) && url.host() != self.home.host()
        {
            return Decision::OpenExternal(url);
        }
        Decision::Block
    }

    pub fn browser_url(&self, current: Option<&Url>) -> Url {
        current
            .filter(|url| self.is_site(url))
            .unwrap_or(&self.home)
            .clone()
    }

    pub fn is_site(&self, url: &Url) -> bool {
        url.scheme() == self.home.scheme()
            && has_no_credentials(url)
            && url.origin() == self.home.origin()
    }
}

pub(crate) fn is_google_com(host: &str) -> bool {
    host == "google.com" || host.ends_with(".google.com")
}

pub(crate) fn is_youtube_com(host: &str) -> bool {
    host == "youtube.com" || host.ends_with(".youtube.com")
}

pub(crate) fn is_regional_google_account(host: &str) -> bool {
    // Google's published ownership list: https://www.google.com/supported_domains
    host.strip_prefix("accounts").is_some_and(|suffix| {
        include_str!("google-regional-domains.txt")
            .split_ascii_whitespace()
            .any(|domain| domain == suffix)
    })
}

pub(crate) fn valid_web_navigation(target: &str, url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && has_no_credentials(url)
        && target.split_once("://").is_some_and(|(_, rest)| {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            !authority.is_empty() && !authority.contains(['@', '\\'])
        })
}

fn has_no_credentials(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Navigation,
    Cancelled,
    UnsupportedBrowser,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started(NavigationId),
    Committed(NavigationId, Option<Url>),
    ResponseStatus(u16),
    Finished(NavigationId),
    Failed(NavigationId, Failure, Option<Url>),
    OfflinePage(bool),
    Terminated,
    Blocked,
    PopupBlocked { user_link: bool },
    External(Url),
}

pub struct BrowserEvent {
    pub generation: u64,
    pub event: Event,
}

impl BrowserEvent {
    pub fn for_generation(self, current: u64) -> Option<Event> {
        (self.generation == current).then_some(self.event)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Loading,
    Ready,
    Failed(Failure),
    Terminated,
}

enum Navigation {
    Idle,
    Retired,
    Expected(NavigationId),
    Active(NavigationId),
}

impl Navigation {
    fn matches(&self, id: NavigationId) -> bool {
        matches!(*self, Self::Expected(current) | Self::Active(current) if current == id)
    }
}

pub struct Model {
    phase: Phase,
    navigation: Navigation,
    latest: NavigationId,
    has_document: bool,
    last_site: Option<Url>,
    failed_site: Option<Url>,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            phase: Phase::Loading,
            navigation: Navigation::Idle,
            latest: 0,
            has_document: false,
            last_site: None,
            failed_site: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn has_document(&self) -> bool {
        self.has_document
    }

    pub fn retire(&mut self) {
        self.navigation = Navigation::Retired;
    }

    pub fn expect(&mut self, id: NavigationId) {
        // Pin queued events to the explicit request, but wait for a document start to show Loading.
        self.latest = id;
        self.navigation = Navigation::Expected(id);
    }

    pub fn expect_history(&mut self, id: NavigationId) {
        self.expect(id);
        // Same-document history moves need not produce a provisional start.
        if self.phase == Phase::Loading && self.has_document {
            self.phase = Phase::Ready;
        }
    }

    pub fn apply(&mut self, event: &Event, policy: &Policy) -> bool {
        match event {
            Event::Started(id) => {
                match self.navigation {
                    Navigation::Retired => return false,
                    _ if *id < self.latest => return false,
                    Navigation::Active(current) if current == *id => return false,
                    Navigation::Idle if self.latest == *id => return false,
                    _ => {}
                }
                self.latest = *id;
                self.navigation = Navigation::Active(*id);
                self.failed_site = None;
                self.phase = Phase::Loading;
            }
            Event::Committed(id, url) if self.navigation.matches(*id) => {
                self.navigation = Navigation::Active(*id);
                self.has_document = true;
                if let Some(url) = url.as_ref().filter(|url| policy.is_site(url)) {
                    self.last_site = Some(url.clone());
                }
            }
            Event::Finished(id) if self.navigation.matches(*id) => {
                self.navigation = Navigation::Idle;
                self.has_document = true;
                if self.phase != Phase::Failed(Failure::Offline) {
                    self.phase = Phase::Ready;
                }
            }
            Event::Failed(id, failure, url) if self.navigation.matches(*id) => {
                self.navigation = Navigation::Idle;
                self.failed_site = url.as_ref().filter(|url| policy.is_site(url)).cloned();
                self.phase = match failure {
                    Failure::Cancelled if self.has_document => Phase::Ready,
                    Failure::Cancelled => Phase::Failed(Failure::Navigation),
                    other => Phase::Failed(*other),
                };
            }
            Event::OfflinePage(offline) => {
                if *offline {
                    if self.phase == Phase::Failed(Failure::Offline) {
                        return false;
                    }
                    self.phase = Phase::Failed(Failure::Offline);
                } else {
                    if self.phase != Phase::Failed(Failure::Offline)
                        || !self.has_document
                        || !matches!(self.navigation, Navigation::Idle)
                    {
                        return false;
                    }
                    self.phase = Phase::Ready;
                }
            }
            Event::Terminated => {
                self.retire();
                self.has_document = false;
                self.phase = Phase::Terminated;
            }
            Event::ResponseStatus(_)
            | Event::Blocked
            | Event::PopupBlocked { .. }
            | Event::External(_) => {}
            _ => return false,
        }
        true
    }

    pub fn recovery_url(&self, current: Option<&Url>, policy: &Policy) -> Url {
        if matches!(self.phase, Phase::Failed(_))
            && let Some(url) = self.failed_site.as_ref().filter(|url| policy.is_site(url))
        {
            return url.clone();
        }
        let safe_current = current.filter(|url| policy.is_site(url));
        policy.browser_url(safe_current.or(self.last_site.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLICK: NavigationKind = NavigationKind::MainFrame { user_link: true };
    const REDIRECT: NavigationKind = NavigationKind::MainFrame { user_link: false };

    #[test]
    fn main_frame_policy_checks_origins_and_only_hands_off_clicked_web_links() {
        let policy = Policy::production();
        for target in [
            HOME,
            SIGN_IN,
            "https://music.youtube.com:443/watch?v=1",
            "https://accounts.google.com/signin",
            "https://myaccount.google.com/",
            "https://security.google.com/",
            "https://consent.youtube.com/",
            "https://consent.google.com/",
        ] {
            assert_eq!(policy.decide(target, REDIRECT), Decision::Allow, "{target}");
        }
        for target in [
            "https://music.youtube.com:444/",
            "http://accounts.google.com/",
            "https://accounts.google.com./signin?token=private",
            "https://user@music.youtube.com/",
            "https://@music.youtube.com/",
            "https:///music.youtube.com/",
            "not a URL",
            "javascript:alert(1)",
            "file:///etc/hosts",
        ] {
            assert_eq!(policy.decide(target, CLICK), Decision::Block, "{target}");
        }
        for target in [
            "https://security.google.com:444/",
            "https://myaccount.google.com.example.org/",
            "https://notgoogle.com/",
        ] {
            assert_eq!(policy.decide(target, REDIRECT), Decision::Block, "{target}");
        }
        let external = "https://music.youtube.com.example.com/link";
        assert_eq!(policy.decide(external, REDIRECT), Decision::Block);
        assert_eq!(
            policy.decide(external, CLICK),
            Decision::OpenExternal(Url::parse(external).unwrap())
        );
    }

    #[test]
    fn popups_are_cancelled_and_subframes_can_load_off_origin() {
        let policy = Policy::production();
        for target in [HOME, "https://accounts.google.com/", "https://example.com/"] {
            assert_eq!(
                policy.decide(target, NavigationKind::Popup),
                Decision::Block
            );
        }
        assert_eq!(
            policy.decide("https://example.com/", NavigationKind::Subframe),
            Decision::Allow
        );
        assert_eq!(
            policy.decide("mailto:example@example.com", NavigationKind::Subframe),
            Decision::Block
        );
    }

    #[test]
    fn only_the_official_youtube_sign_in_continuation_is_allowed_as_a_redirect() {
        let policy = Policy::production();
        let continuation = "https://www.youtube.com/signin?action_handle_signin=true&app=desktop";
        assert_eq!(policy.decide(continuation, REDIRECT), Decision::Allow);
        assert_eq!(policy.decide(continuation, CLICK), Decision::Block);
        for target in [
            "https://www.youtube.com/",
            "https://www.youtube.com/signin",
            "https://www.youtube.com:444/signin?action_handle_signin=true",
            "https://www.youtube.com.evil.example/signin?action_handle_signin=true",
        ] {
            assert_eq!(policy.decide(target, REDIRECT), Decision::Block);
        }
    }

    #[test]
    fn youtube_follow_up_pages_are_allowed_only_during_sign_in() {
        let policy = Policy::production();
        for target in [
            "https://www.youtube.com/",
            "https://accounts.youtube.com/accounts/SetSID?state=test",
        ] {
            assert_eq!(policy.decide(target, REDIRECT), Decision::Block);
            assert_eq!(
                policy.decide_in_sign_in(target, REDIRECT, true),
                Decision::Allow
            );
            assert_eq!(
                policy.decide_in_sign_in(target, CLICK, true),
                Decision::Allow
            );
            assert_eq!(
                policy.decide_in_sign_in(target, NavigationKind::Popup, true),
                Decision::Block
            );
        }
        let regional = "https://accounts.google.co.in/accounts/SetSID?state=test";
        assert_eq!(policy.decide(regional, REDIRECT), Decision::Block);
        assert_eq!(
            policy.decide_in_sign_in(regional, REDIRECT, true),
            Decision::Allow
        );
        assert_eq!(
            policy.decide_in_sign_in(regional, CLICK, true),
            Decision::Block
        );
        for target in [
            "https://myaccount.google.com:444/",
            "https://accounts.youtube.com.evil.example/accounts/SetSID",
            "http://accounts.youtube.com/accounts/SetSID",
            "https://www.youtube.com:444/",
            "https://accounts.google.co.in/other",
            "https://accounts.google.co.in.fake.example/accounts/SetSID",
            "https://accounts.google.co.in:444/accounts/SetSID",
        ] {
            assert_eq!(
                policy.decide_in_sign_in(target, REDIRECT, true),
                Decision::Block
            );
        }
    }

    #[test]
    fn browser_fallback_uses_only_current_music_url() {
        let policy = Policy::production();
        let current = Url::parse("https://music.youtube.com/watch?v=same-document").unwrap();
        assert_eq!(policy.browser_url(Some(&current)), current);

        for target in [
            "https://accounts.google.com/signin?token=private",
            "https://consent.youtube.com/",
            "https://music.youtube.com:8080/",
            "https://user@music.youtube.com/",
            "blob:https://music.youtube.com/id",
        ] {
            let url = Url::parse(target).unwrap();
            assert_eq!(policy.browser_url(Some(&url)).as_str(), HOME, "{target}");
        }
        assert_eq!(policy.browser_url(None).as_str(), HOME);
    }

    #[test]
    fn reload_rejects_stale_events_before_and_after_new_start() {
        let policy = Policy::production();
        let mut model = Model::new();
        assert_eq!(model.phase(), Phase::Loading);
        assert!(model.apply(&Event::Started(1), &policy));
        model.retire();
        assert!(!model.apply(&Event::Finished(1), &policy));

        model.expect(2);
        assert!(!model.apply(&Event::Started(1), &policy));
        assert!(!model.apply(&Event::Failed(1, Failure::Offline, None), &policy));
        assert!(!model.apply(&Event::Failed(1, Failure::Cancelled, None), &policy));
        assert!(model.apply(&Event::Started(2), &policy));
        assert!(!model.apply(&Event::Finished(1), &policy));
        assert!(!model.apply(&Event::Failed(1, Failure::Navigation, None), &policy));
        assert!(!model.apply(&Event::Failed(1, Failure::Cancelled, None), &policy));
        assert_eq!(model.phase(), Phase::Loading);
        assert!(model.apply(&Event::Finished(2), &policy));
        assert_eq!(model.phase(), Phase::Ready);
        assert!(model.apply(&Event::Started(4), &policy));
        assert!(model.apply(&Event::Failed(4, Failure::Offline, None), &policy));
        assert_eq!(model.phase(), Phase::Failed(Failure::Offline));
    }

    #[test]
    fn queued_process_exit_and_policy_events_cannot_overwrite_a_retry() {
        let policy = Policy::production();
        let mut model = Model::new();
        model.expect(2);
        for event in [
            Event::Terminated,
            Event::Blocked,
            Event::External(Url::parse("https://example.com/").unwrap()),
        ] {
            assert!(
                BrowserEvent {
                    generation: 1,
                    event
                }
                .for_generation(2)
                .is_none()
            );
        }
        assert!(model.apply(&Event::Started(2), &policy));
        assert!(model.apply(&Event::Finished(2), &policy));
        assert_eq!(model.phase(), Phase::Ready);
    }

    #[test]
    fn history_supersedes_a_pending_load_without_waiting_on_same_document_moves() {
        let policy = Policy::production();
        let mut model = Model::new();
        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Committed(1, None), &policy));
        model.expect(2);
        model.expect_history(3);
        assert_eq!(model.phase(), Phase::Ready);
        assert!(!model.apply(&Event::Started(2), &policy));
        assert!(model.apply(&Event::Started(4), &policy));
        assert!(!model.apply(&Event::Finished(3), &policy));
        assert!(model.apply(&Event::Finished(4), &policy));
    }

    #[test]
    fn offline_page_reports_survive_finish_and_clear_when_the_promo_goes_away() {
        let policy = Policy::production();
        let mut model = Model::new();
        let home = Url::parse(HOME).unwrap();
        model.expect(1);
        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Committed(1, Some(home.clone())), &policy));
        assert!(model.apply(&Event::OfflinePage(true), &policy));
        assert!(model.apply(&Event::Finished(1), &policy));
        assert_eq!(model.phase(), Phase::Failed(Failure::Offline));
        assert_eq!(model.recovery_url(Some(&home), &policy), home);
        assert!(model.apply(&Event::OfflinePage(false), &policy));
        assert_eq!(model.phase(), Phase::Ready);

        // A report that arrives while a navigation is still in flight can only
        // mark offline; clearing waits until the document settles.
        model.expect(2);
        assert!(model.apply(&Event::Started(2), &policy));
        assert!(!model.apply(&Event::OfflinePage(false), &policy));
        assert!(model.apply(&Event::OfflinePage(true), &policy));
        assert!(!model.apply(&Event::OfflinePage(false), &policy));
        assert!(model.apply(&Event::Finished(2), &policy));
        assert_eq!(model.phase(), Phase::Failed(Failure::Offline));
        assert!(model.apply(&Event::OfflinePage(false), &policy));
        assert_eq!(model.phase(), Phase::Ready);
    }

    #[test]
    fn termination_recovers_to_current_music_or_last_music_commit() {
        let policy = Policy::production();
        let mut model = Model::default();
        let listening = Url::parse("https://music.youtube.com/playlist?list=1").unwrap();
        let account = Url::parse("https://accounts.google.com/signin?token=private").unwrap();
        let current = Url::parse("https://music.youtube.com/watch?v=2").unwrap();
        assert_eq!(model.recovery_url(Some(&account), &policy).as_str(), HOME);
        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Committed(1, Some(listening.clone())), &policy));
        assert!(model.apply(&Event::Finished(1), &policy));
        assert!(model.apply(&Event::Started(2), &policy));
        assert!(model.apply(&Event::Committed(2, Some(account.clone())), &policy));
        assert!(model.apply(&Event::Terminated, &policy));
        assert!(!model.apply(&Event::Finished(2), &policy));
        assert!(!model.apply(&Event::Started(3), &policy));
        assert_eq!(model.phase(), Phase::Terminated);
        assert_eq!(model.recovery_url(Some(&account), &policy), listening);
        assert_eq!(model.recovery_url(Some(&current), &policy), current);

        model.expect(4);
        assert!(model.apply(&Event::Started(4), &policy));
        assert!(model.apply(&Event::Finished(4), &policy));
        assert_eq!(model.phase(), Phase::Ready);
    }

    #[test]
    fn retry_prefers_the_failed_music_route_and_excludes_account_routes() {
        let policy = Policy::production();
        let mut model = Model::new();
        let previous = Url::parse("https://music.youtube.com/watch?v=previous").unwrap();
        let failed = Url::parse("https://music.youtube.com/watch?v=failed").unwrap();
        let account = Url::parse("https://accounts.google.com/signin?token=private").unwrap();

        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Committed(1, Some(previous.clone())), &policy));
        assert!(model.apply(&Event::Finished(1), &policy));
        assert!(model.apply(&Event::Started(2), &policy));
        assert!(model.apply(
            &Event::Failed(2, Failure::Offline, Some(failed.clone())),
            &policy
        ));
        assert_eq!(model.recovery_url(Some(&previous), &policy), failed);

        assert!(model.apply(&Event::Started(3), &policy));
        assert_eq!(model.recovery_url(Some(&previous), &policy), previous);
        assert!(model.apply(
            &Event::Failed(3, Failure::Navigation, Some(account.clone())),
            &policy
        ));
        assert_eq!(model.recovery_url(Some(&previous), &policy), previous);
        assert_eq!(model.recovery_url(Some(&account), &policy), previous);
    }

    #[test]
    fn cancelling_without_a_document_leaves_an_actionable_failure() {
        let policy = Policy::production();
        let mut model = Model::new();
        model.expect(1);
        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Failed(1, Failure::Cancelled, None), &policy));
        assert_eq!(model.phase(), Phase::Failed(Failure::Navigation));
        assert!(!model.apply(&Event::Finished(1), &policy));
    }

    #[test]
    fn cancelling_with_a_previous_document_keeps_it_ready() {
        let policy = Policy::production();
        let mut model = Model::new();
        assert!(model.apply(&Event::Started(1), &policy));
        assert!(model.apply(&Event::Committed(1, None), &policy));
        assert!(model.apply(&Event::Finished(1), &policy));
        model.retire();
        model.expect(2);
        assert_eq!(model.phase(), Phase::Ready);
        assert!(model.apply(&Event::Failed(2, Failure::Cancelled, None), &policy));
        assert_eq!(model.phase(), Phase::Ready);
        assert!(model.apply(&Event::Started(3), &policy));
        assert!(model.apply(&Event::Failed(3, Failure::Cancelled, None), &policy));
        assert_eq!(model.phase(), Phase::Ready);
        assert!(!model.apply(&Event::Finished(3), &policy));
    }

    #[cfg(feature = "fixture")]
    #[test]
    fn fixture_requires_loopback_and_only_allows_its_origin_in_the_main_frame() {
        let url = |input| Url::parse(input).unwrap();
        for target in [
            "http://localhost:1234/",
            "http://127.0.0.1/",
            "http://127.0.0.1:80/",
            "https://127.0.0.1:1234/",
            "http://user@127.0.0.1:1234/",
        ] {
            assert!(Policy::fixture(url(target)).is_err(), "{target}");
        }
        let home = url("http://127.0.0.1:1234/");
        let policy = Policy::fixture(home.clone()).unwrap();
        let matching = "http://127.0.0.1:1234/other";
        assert_eq!(policy.decide(matching, REDIRECT), Decision::Allow);
        assert_eq!(policy.browser_url(Some(&url(matching))), url(matching));
        assert_eq!(
            policy.decide("http://127.0.0.1:2345/", CLICK),
            Decision::Block
        );
        for target in [
            "http://127.0.0.1:2345/",
            HOME,
            "https://accounts.google.com/",
        ] {
            assert_eq!(policy.decide(target, REDIRECT), Decision::Block, "{target}");
            assert_eq!(policy.browser_url(Some(&url(target))), home);
        }
    }
}
