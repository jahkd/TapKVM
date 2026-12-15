//! This machine's TPM device (D135): finding and opening it. Hardware only;
//! what is done with it lives in `mod.rs` and `tpm.rs` (tested with a fake TPM).

#[cfg(unix)]
use super::tpm::Sealer;
use super::tpm::{self, Detected, DevTpm, Tpm};
#[cfg(unix)]
use anyhow::{Result, anyhow};

/// The TPM here, if any: what was found, the opened device, or why it
/// couldn't be opened.
pub(super) fn here() -> (Option<Detected>, Option<Tpm<DevTpm>>, Option<String>) {
    // Unit tests never touch the machine's TPM (the fake one is tested).
    let detected = if cfg!(test) { None } else { tpm::detect_here() };
    let mut open_error = None;
    let dev = detected.as_ref().and_then(|d| match DevTpm::open(&d.device) {
        Ok(t) => Some(Tpm::new(t)),
        Err(e) => {
            open_error = Some(format!("{e:#}"));
            None
        }
    });
    (detected, dev, open_error)
}

#[cfg(unix)]
/// The TPM this device is bound to, opened for unsealing.
pub(super) fn open_here() -> Result<Box<dyn Sealer>> {
    let d = tpm::detect_here().ok_or_else(|| anyhow!("the TPM this device is bound to is not present"))?;
    Ok(Box::new(Tpm::new(DevTpm::open(&d.device)?)))
}
