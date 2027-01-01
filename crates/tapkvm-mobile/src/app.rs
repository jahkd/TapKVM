//! Which app runs this engine. The app says it one time, before all other calls. The engine
//! names it to the boxes, to github.com, in the diagnostics and in the recordings.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct App {
    /// `Android`, or `iOS` for iPhone and iPad.
    pub system: &'static str,
    /// The version of the app (its own Cargo.toml, not the one of this crate).
    pub version: &'static str,
}

impl App {
    /// The name in docs/PROTOCOL.md. The box shows it in its list of devices.
    pub fn platform(self) -> &'static str {
        if self.system == "iOS" { "ios" } else { "android" }
    }
}

static APP: OnceLock<App> = OnceLock::new();

/// Set by the app at its start. A second call changes nothing.
pub fn set(app: App) {
    APP.get_or_init(|| app);
}

pub fn get() -> App {
    APP.get().copied().unwrap_or(App { system: "Android", version: env!("CARGO_PKG_VERSION") })
}

static DEVICE: OnceLock<String> = OnceLock::new();

/// The system and the model in words, for the details of this viewer on the box (D259). Set once.
pub fn describe(device: String) {
    DEVICE.get_or_init(|| device);
}

pub fn device() -> &'static str {
    DEVICE.get().map_or("", String::as_str)
}

/// `TapKVM-Android/1.2.3`, as github.com sees it.
pub fn agent() -> String {
    let a = get();
    format!("TapKVM-{}/{}", a.system, a.version)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_box_sees_the_platform() {
        let of = |system| super::App { system, version: "1.0.0" }.platform();
        assert_eq!((of("iOS"), of("Android")), ("ios", "android"));
    }

    #[test]
    fn github_sees_the_app_and_its_version() {
        assert_eq!(super::agent(), concat!("TapKVM-Android/", env!("CARGO_PKG_VERSION")));
    }
}
