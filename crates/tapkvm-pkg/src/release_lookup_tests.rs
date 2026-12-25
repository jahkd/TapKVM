//! Which release is the newest of the server or of the clients (D179). GitHub's
//! answers come from a map: no network here.

use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

const API: &str = "https://api.github.com/repos/o/tapkvm";

/// GitHub's answers by path; a path that is not there is a 404.
#[derive(Default)]
struct Hub {
    answers: HashMap<String, std::result::Result<Value, String>>,
    asked: RefCell<Vec<String>>,
}

impl Hub {
    fn tags(mut self, part: Part, tags: &[&str]) -> Self {
        let refs: Vec<Value> = tags.iter().map(|t| json!({ "ref": format!("refs/tags/{t}") })).collect();
        self.answers.insert(format!("{API}/git/matching-refs/tags/{}", part.prefix()), Ok(json!(refs)));
        self
    }
    fn release(mut self, tag: &str) -> Self {
        self.answers.insert(format!("{API}/releases/tags/{tag}"), Ok(json!({ "tag_name": tag })));
        self
    }
    fn latest(mut self, tag: &str) -> Self {
        self.answers.insert(format!("{API}/releases/latest"), Ok(json!({ "tag_name": tag })));
        self
    }
    fn fails(mut self, path: &str) -> Self {
        self.answers.insert(format!("{API}/{path}"), Err("GitHub answers 403".into()));
        self
    }
    /// The tag of the newest release for a program of `part` that runs `running`.
    fn newest(&self, part: Part, running: &str) -> std::result::Result<String, String> {
        let get = |url: String| {
            self.asked.borrow_mut().push(url.clone());
            let r = match self.answers.get(&url) {
                Some(Ok(v)) => Ok(Some(v.to_string().into_bytes())),
                Some(Err(e)) => Err(e.clone()),
                None => Ok(None),
            };
            async move { r }
        };
        let f = pin!(newest_release("o/tapkvm", part, running, get));
        match f.poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(r) => r.map(|v| v["tag_name"].as_str().unwrap().to_string()),
            Poll::Pending => panic!("nothing here waits"),
        }
    }
    fn asked_latest(&self) -> bool {
        self.asked.borrow().iter().any(|u| u.ends_with("/releases/latest"))
    }
}

#[test]
fn a_part_reads_its_own_tags_and_the_joint_ones() {
    assert_eq!(tag_version("server-v1.4.0", Part::Server), Some("1.4.0"));
    assert_eq!(tag_version("client-v1.4.0", Part::Server), None);
    assert_eq!(tag_version("client-v1.4.0", Part::Client), Some("1.4.0"));
    assert_eq!(tag_version("v1.3.0", Part::Client), Some("1.3.0"));
    assert_eq!(tag_version("v1.3.0", Part::Server), Some("1.3.0"));
    for bad in [
        "server-v1.4.0-rc.1",
        "server-v1.4",
        "server-v1.4.0.1",
        "server-1.4.0",
        "server-vx.y.z",
        "server-v+1.4.0",
        "1.4.0",
        "v",
        "latest",
        "",
    ] {
        assert_eq!(tag_version(bad, Part::Server), None, "{bad}");
    }
}

#[test]
fn candidates_sort_by_number() {
    let refs = |t: &[&str]| json!(t.iter().map(|t| json!({ "ref": format!("refs/tags/{t}") })).collect::<Vec<_>>());
    let r = refs(&["server-v1.10.0", "server-v1.11.0-rc.1", "server-v1.3.1", "server-v1.9.0"]);
    assert_eq!(candidates(&r, Part::Server), ["server-v1.10.0", "server-v1.9.0", "server-v1.3.1"]);
    assert_eq!(candidates(&r, Part::Client), Vec::<String>::new());
    // A joint tag is found through "Latest", never here.
    assert_eq!(candidates(&refs(&["v9.0.0"]), Part::Server), Vec::<String>::new());
    let many: Vec<String> = (1..=9).map(|n| format!("client-v1.{n}.0")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(
        candidates(&refs(&many), Part::Client),
        ["client-v1.9.0", "client-v1.8.0", "client-v1.7.0", "client-v1.6.0", "client-v1.5.0"]
    );
    for junk in [json!({}), json!(null), json!([1, {}, { "ref": 5 }, { "ref": "server-v1.4.0" }])] {
        assert_eq!(candidates(&junk, Part::Server), Vec::<String>::new());
    }
}

/// The newest tag can be of a draft, or of a build that was given up (1.1.7).
#[test]
fn a_draft_or_empty_tag_gives_the_release_before_it() {
    let h = Hub::default().tags(Part::Server, &["server-v1.9.0", "server-v1.10.0"]).release("server-v1.9.0").latest("v1.3.0");
    assert_eq!(h.newest(Part::Server, "1.3.0").unwrap(), "server-v1.9.0");
    // A release marked as a pre-release does not count.
    let mut h = Hub::default().tags(Part::Client, &["client-v1.4.0", "client-v1.5.0"]).release("client-v1.4.0").latest("v1.3.0");
    h.answers.insert(format!("{API}/releases/tags/client-v1.5.0"), Ok(json!({ "tag_name": "client-v1.5.0", "prerelease": true })));
    assert_eq!(h.newest(Part::Client, "1.3.0").unwrap(), "client-v1.4.0");
}

/// GitHub limits requests (403, 429): that is a failed check, never "nothing newer".
#[test]
fn a_failed_request_is_an_error() {
    let base = || Hub::default().tags(Part::Server, &["server-v1.4.0"]).release("server-v1.4.0").latest("v1.3.0");
    assert!(base().fails("git/matching-refs/tags/server-v").newest(Part::Server, "1.3.0").is_err());
    assert!(base().fails("releases/tags/server-v1.4.0").newest(Part::Server, "1.3.0").is_err());
    assert!(base().fails("releases/latest").newest(Part::Server, "1.4.0").is_err());
    assert!(Hub::default().newest(Part::Server, "1.3.0").is_err(), "no release at all");
    let mut h = base();
    h.answers.insert(format!("{API}/releases/tags/server-v1.4.0"), Ok(json!({ "tag_name": "server-v9.9.9" })));
    assert!(h.newest(Part::Server, "1.3.0").is_err(), "the answer is for another tag");
}

/// The way back when the lookup by part has a fault: a joint release still reaches this program.
#[test]
fn a_failed_part_lookup_still_finds_a_newer_joint_release() {
    let h = Hub::default().fails("git/matching-refs/tags/client-v").latest("v1.3.1");
    assert_eq!(h.newest(Part::Client, "1.3.0").unwrap(), "v1.3.1");
}

/// As before 1.3.0: also a fork, or a repository of the owner's own.
#[test]
fn without_split_tags_the_latest_release_counts() {
    let h = Hub::default().tags(Part::Server, &[]).latest("v1.3.0");
    assert_eq!(h.newest(Part::Server, "1.2.0").unwrap(), "v1.3.0");
    let h = Hub::default().tags(Part::Server, &[]).latest("nightly");
    assert_eq!(h.newest(Part::Server, "1.2.0").unwrap(), "nightly", "the program sees that it is no version");
}

#[test]
fn a_newer_joint_release_wins() {
    let h = |latest: &str| Hub::default().tags(Part::Server, &["server-v1.4.0"]).release("server-v1.4.0").latest(latest);
    assert_eq!(h("v1.5.0").newest(Part::Server, "1.4.0").unwrap(), "v1.5.0");
    // The running release, so it can be installed again (D163).
    assert_eq!(h("v1.3.0").newest(Part::Server, "1.4.0").unwrap(), "server-v1.4.0");
    // The other part's release marked as "Latest" by mistake changes nothing.
    assert_eq!(h("client-v9.0.0").newest(Part::Server, "1.4.0").unwrap(), "server-v1.4.0");
}

/// D199: `server-v1.4.0`, `client-v1.4.0` and the joint `v1.4.0`, which is "Latest", are all there.
#[test]
fn every_copy_finds_its_update_with_all_three_releases_present() {
    let hub = || {
        Hub::default()
            .tags(Part::Server, &["server-v1.3.2", "server-v1.4.0"])
            .tags(Part::Client, &["client-v1.3.2", "client-v1.4.0"])
            .release("server-v1.3.2")
            .release("client-v1.3.2")
            .release("server-v1.4.0")
            .release("client-v1.4.0")
            .latest("v1.4.0")
    };
    // 1.3.0 and later look for their part first.
    for running in ["1.3.0", "1.3.1", "1.3.2"] {
        assert_eq!(hub().newest(Part::Server, running).unwrap(), "server-v1.4.0", "{running}");
        assert_eq!(hub().newest(Part::Client, running).unwrap(), "client-v1.4.0", "{running}");
    }
    // The same version from the joint release is not a second update.
    assert_eq!(hub().newest(Part::Server, "1.4.0").unwrap(), "server-v1.4.0");
    // The joint release is public before its parts, or the lookup by part fails.
    let mut early = hub();
    early.answers.remove(&format!("{API}/releases/tags/server-v1.4.0"));
    assert_eq!(early.newest(Part::Server, "1.3.2").unwrap(), "v1.4.0");
    assert_eq!(hub().fails("git/matching-refs/tags/client-v").newest(Part::Client, "1.3.2").unwrap(), "v1.4.0");
    // A later release of one part wins over the joint one, which stays "Latest".
    let later = hub().tags(Part::Server, &["server-v1.4.0", "server-v1.4.1"]).release("server-v1.4.1");
    assert_eq!(later.newest(Part::Server, "1.4.0").unwrap(), "server-v1.4.1");
    assert_eq!(later.newest(Part::Client, "1.4.0").unwrap(), "client-v1.4.0");
    // Copies from before 1.3.0 read only "Latest". Its tag gives a version for both parts.
    for part in [Part::Server, Part::Client] {
        assert_eq!(tag_version("v1.4.0", part), Some("1.4.0"));
    }
}

#[test]
fn latest_is_not_asked_when_the_part_has_a_newer_release() {
    let h = Hub::default().tags(Part::Client, &["client-v1.4.0"]).release("client-v1.4.0").latest("v1.3.0");
    assert_eq!(h.newest(Part::Client, "1.3.0").unwrap(), "client-v1.4.0");
    assert!(!h.asked_latest());
    assert_eq!(h.newest(Part::Client, "1.4.0-rc.1").unwrap(), "client-v1.4.0", "a release is newer than its pre-release");
    assert!(!h.asked_latest());
}
