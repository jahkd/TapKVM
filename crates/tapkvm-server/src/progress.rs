//! What the root helper is doing in a long action (D161): one step and a rough
//! percentage, set by the installers as they go and read by the server's task
//! for the bell (`NetdRequest::Progress`). The helper runs one long install at
//! a time (each holds its own lock), so one slot is enough; it is cleared when
//! the action ends.

use std::sync::Mutex;

static NOW: Mutex<Option<(String, Option<u8>)>> = Mutex::new(None);

pub fn set(step: impl Into<String>, progress: Option<u8>) {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some((step.into(), progress.map(|p| p.min(100))));
}

pub fn clear() {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn get() -> Option<(String, Option<u8>)> {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Clears the step when the action it belongs to ends, however it ends.
pub struct Scope;

impl Scope {
    pub fn start(step: impl Into<String>, progress: Option<u8>) -> Self {
        set(step, progress);
        Scope
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_lasts_while_its_action_runs() {
        {
            let _s = Scope::start("Downloading cloudflared 2026.12.2", Some(30));
            assert_eq!(get(), Some(("Downloading cloudflared 2026.12.2".into(), Some(30))));
            set("Checking the download", Some(250));
            assert_eq!(get().unwrap().1, Some(100), "at most 100");
        }
        assert_eq!(get(), None, "cleared when the action ends");
    }
}
