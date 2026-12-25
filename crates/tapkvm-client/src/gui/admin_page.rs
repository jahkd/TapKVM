//! The box's admin page from this window (D185): in the ⋯ menu of a saved box, and in File for
//! the box that plays; and the switch for the admin page over the internet. The browser gets a one-time
//! link to a proxy in this program ([`tapkvm_reach::page`]), at home and away.

use super::dialogs::Dialog;
use super::{AsyncResult, TapKvmApp};
use crate::{config::ServerEntry, net, tls};
use eframe::egui;
use tapkvm_reach::page::{Confirm, PageApi, PageError, PageProxy, PageStatus};

/// What the box is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAsk {
    Status,
    Open,
    /// The switch: the admin page over the internet.
    Remote(bool),
}

/// The answer to a [`PageAsk`].
pub(super) enum PageAnswer {
    Status(PageStatus),
    Opened(PageProxy),
    Remote(bool),
}

impl TapKvmApp {
    /// Open the admin page, or its switch (`remote`), of a box of the list, or of the one that plays.
    pub(super) fn admin_page_of(&mut self, server: Option<ServerEntry>, remote: bool, ctx: &egui::Context) {
        self.page_box = server;
        if remote {
            self.dialog = Some(Dialog::PageRemote { status: None });
            self.admin_page_ask(PageAsk::Status, None, ctx);
        } else {
            self.notify("Opening the admin page…".into());
            self.admin_page_ask(PageAsk::Open, None, ctx);
        }
    }

    /// Ask the box; the answer comes to [`Self::admin_page_answer`]. `confirm`: what the
    /// person typed in the confirmation, none the first time.
    pub(super) fn admin_page_ask(&mut self, ask: PageAsk, confirm: Option<Confirm>, ctx: &egui::Context) {
        let Some(server) = self.page_box.clone().or_else(|| self.current.clone()) else { return };
        self.page_opening |= ask == PageAsk::Open;
        let (tx, ctx) = (self.results_tx.clone(), ctx.clone());
        self.rt.spawn(async move {
            // Registers the box with its tunnel, and finds the way.
            net::reach(&server).await;
            let (pinned, _) = tls::client_config(Some(&server.fingerprint));
            let api = PageApi { target: server.host_port(), pinned, token: server.token.clone() };
            let (typed, c) = (confirm.is_some(), confirm.unwrap_or_default());
            let r = match ask {
                PageAsk::Status => api.status().await.map(PageAnswer::Status),
                PageAsk::Open => api.open(&c).await.map(PageAnswer::Opened),
                PageAsk::Remote(on) => api.set_remote(on, &c).await.map(PageAnswer::Remote),
            };
            let _ = tx.send(AsyncResult::AdminPage(server.host_port(), ask, typed, r));
            ctx.request_repaint();
        });
    }

    pub(super) fn admin_page_answer(&mut self, host: String, ask: PageAsk, typed: bool, r: Result<PageAnswer, PageError>) {
        self.page_opening &= ask != PageAsk::Open;
        // Another box, or none, since the question. A new address (D192) is the same box.
        if self.page_box.as_ref().or(self.current.as_ref()).is_none_or(|c| c.host_port() != host && !c.was.contains(&host)) {
            return;
        }
        // The person closed the window that waits for this answer.
        let waits = match &self.dialog {
            Some(Dialog::PageConfirm { ask: a, .. }) => *a == ask,
            Some(Dialog::PageRemote { .. }) => ask != PageAsk::Open,
            _ => false,
        };
        let dropped = (typed || ask == PageAsk::Status) && !waits;
        match r {
            Ok(PageAnswer::Status(s)) if !dropped => self.dialog = Some(Dialog::PageRemote { status: Some(Ok(s)) }),
            Ok(PageAnswer::Opened(p)) if !dropped => {
                if waits {
                    self.dialog = None;
                }
                self.open_link = Some(p.link().to_string());
                // The page works while this is kept: until the next one, or this program ends.
                self.admin_page = Some(p);
                self.notify("The admin page opens in your browser. It works while this program runs.".into());
            }
            Ok(PageAnswer::Remote(on)) => {
                if waits {
                    self.dialog = None;
                }
                self.notify(format!("The admin page over the internet is {}.", if on { "on" } else { "off" }));
            }
            Ok(_) => {}
            Err(_) if dropped => {}
            // The person has another dialog open: its text is not lost for this question.
            Err(PageError::Confirm { .. } | PageError::Wrong { .. }) if self.dialog.is_some() && !waits => {
                self.notify(
                    "The box wants a check before it opens the admin page. Close this window and choose the admin page again.".into(),
                );
            }
            Err(PageError::Confirm { totp }) => {
                self.dialog = Some(Dialog::PageConfirm { ask, totp, text: String::new(), error: None, busy: false });
            }
            Err(PageError::Wrong { totp, why }) => {
                self.dialog = Some(Dialog::PageConfirm { ask, totp, text: String::new(), error: Some(why), busy: false });
            }
            // An older box: its page at its own address, as before 1.3.0.
            Err(PageError::TooOld) if ask == PageAsk::Open && !self.away(&host) => {
                self.open_link = Some(format!("https://{host}/"));
            }
            Err(e) => {
                let why = match e {
                    PageError::Failed(w) => w,
                    _ => "The box is too old for this. Update it first.".to_string(),
                };
                match (&mut self.dialog, ask) {
                    (Some(Dialog::PageRemote { status }), PageAsk::Status) => *status = Some(Err(why)),
                    (Some(Dialog::PageConfirm { error, busy, .. }), _) => (*error, *busy) = (Some(why), false),
                    _ => self.notify(why),
                }
            }
        }
    }
}

impl TapKvmApp {
    /// The name of the box that the question is for.
    pub(super) fn page_box_name(&self) -> String {
        self.page_box.as_ref().or(self.current.as_ref()).map(|b| b.name.clone()).unwrap_or_default()
    }

    /// The box of the question answers only through its tunnel now.
    fn away(&self, host: &str) -> bool {
        match &self.page_box {
            Some(_) => tapkvm_reach::route::current(host) == Some(tapkvm_reach::route::Way::Tunnel),
            None => self.shared.lock().unwrap().conn.tunnel,
        }
    }
}

/// What the switch window says, and the button it has: its label and the new state.
pub(super) fn remote_words(s: &PageStatus) -> (&'static str, Option<(&'static str, bool)>) {
    match (s.tunnel, s.remote, s.can_change) {
        (false, ..) => {
            ("The box has no remote access. An administrator turns it on in the admin page: Settings → Network → Remote access.", None)
        }
        (_, true, true) => {
            ("On. Administrators can open the admin page from the internet with their signed-in TapKVM apps.", Some(("Turn off", false)))
        }
        (_, false, true) => ("Off. The admin page opens only on the network of the box.", Some(("Turn on", true))),
        (_, true, false) => ("On. Only an administrator can change this.", None),
        (_, false, false) => ("Off. Only an administrator can change this.", None),
    }
}
