//! What the app asks the video hardware of a phone for. Some decoders refuse each setup that
//! has a value they do not know (D265). Then the app asks for less.

use tapkvm_proto::h264::Info;

/// The values of one setup: the names of Android, and numbers.
pub type Values = Vec<(&'static str, i32)>;

/// The setups to try, the best one first. Each later one has fewer values.
pub fn setups(s: &Info) -> [Values; 3] {
    let size = vec![("width", s.width as i32), ("height", s.height as i32)];
    let mut usual = size.clone();
    usual.extend([
        // A keyframe of a full screen of text is large.
        ("max-input-size", (s.width * s.height).max(1 << 20) as i32),
        // The colours as the software decoder reads them (`tapkvm_proto::yuv`). A stream that names its own
        // colours has the last word: BT.709 is 1, BT.601 is 4. Full range is 1, limited is 2.
        ("color-standard", if s.colours.bt709 { 1 } else { 4 }),
        ("color-range", if s.colours.full { 1 } else { 2 }),
        ("color-transfer", 3),
    ]);
    let mut all = usual.clone();
    // Each picture as soon as it is decoded, and before other work of the phone.
    all.extend([("low-latency", 1), ("priority", 0)]);
    [all, usual, size]
}

/// Open the decoder with the first setup that it takes. The answer has the number of setups
/// that it refused. If it takes none, the error is that of the first and of the last one.
pub fn first_that_opens<T>(setups: &[Values], mut open: impl FnMut(&Values) -> Result<T, String>) -> Result<(T, usize), String> {
    let mut errors: Vec<String> = vec![];
    for (n, v) in setups.iter().enumerate() {
        match open(v) {
            Ok(t) => return Ok((t, n)),
            Err(e) => {
                log::warn!("tapkvm: the decoder refused setup {} of {}: {e}", n + 1, setups.len());
                errors.push(e);
            }
        }
    }
    errors.dedup();
    Err(match &errors[..] {
        [] => "no setup".into(),
        [one] => one.clone(),
        [first, .., last] => format!("{first}. With the size alone: {last}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tapkvm_proto::yuv::Colours;

    fn info(bt709: bool, full: bool) -> Info {
        Info { width: 1280, height: 1024, profile: 77, level: 40, reorder: Some(0), colours: Colours { bt709, full }, common: true }
    }

    fn has(v: &Values, name: &str) -> Option<i32> {
        v.iter().find(|(n, _)| *n == name).map(|(_, x)| *x)
    }

    #[test]
    fn each_setup_asks_for_less_than_the_one_before() {
        let [all, usual, size] = setups(&info(true, false));
        assert_eq!((has(&all, "low-latency"), has(&all, "priority")), (Some(1), Some(0)));
        assert_eq!((has(&usual, "low-latency"), has(&usual, "priority")), (None, None));
        assert!(usual.iter().all(|v| all.contains(v)) && size.iter().all(|v| usual.contains(v)));
        assert_eq!(size, [("width", 1280), ("height", 1024)]);
        assert_eq!(
            (has(&usual, "color-standard"), has(&usual, "color-range"), has(&usual, "max-input-size")),
            (Some(1), Some(2), Some(1_310_720))
        );
        let [all, ..] = setups(&info(false, true));
        assert_eq!((has(&all, "color-standard"), has(&all, "color-range")), (Some(4), Some(1)));
    }

    /// The decoder of a Spreadtrum T618: it refuses a setup that has "low-latency".
    #[test]
    fn a_decoder_that_refuses_low_latency_opens_with_the_next_setup() {
        let mut tries = 0;
        let got = first_that_opens(&setups(&info(false, false)), |v| {
            tries += 1;
            if has(v, "low-latency").is_some() { Err("configure: ErrorUnknown".to_string()) } else { Ok(v.len()) }
        });
        assert_eq!((got, tries), (Ok((6, 1)), 2));
    }

    #[test]
    fn a_good_decoder_gets_one_setup_and_a_bad_one_gets_all() {
        let mut tries = 0;
        let good = first_that_opens(&setups(&info(false, false)), |_| {
            tries += 1;
            Ok(())
        });
        assert_eq!((good, tries), (Ok(((), 0)), 1));
        let same = first_that_opens::<()>(&setups(&info(false, false)), |_| Err("x does not open".into()));
        assert_eq!(same, Err("x does not open".to_string()), "one reason, said one time");
        let other = first_that_opens::<()>(&setups(&info(false, false)), |v| Err(format!("configure {}", v.len())));
        assert_eq!(other, Err("configure 8. With the size alone: configure 2".to_string()));
    }
}
