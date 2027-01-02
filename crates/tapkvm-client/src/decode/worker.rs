//! The graphics chip in a process of its own.
//!
//! The app starts itself again with `video-decoder N` (N: the way to the chip times
//! [`MOST_CHIPS`], and how many graphics chips to pass over) and talks to it through its standard input and output: one access unit
//! in, one answer out. A driver that crashes, hangs or prints text ends the use of the
//! hardware, never the app. The access units come from the network, so also a fault in
//! the parsers of the driver stays in that process.
//!
//! Each message is one byte (what it is), four bytes (length, little-endian) and the content.

use super::{Claim, D3D11, Decoder, Size, TestClip, V4L2, VAAPI, VIDEO_TOOLBOX, VULKAN};
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::Duration;
use tapkvm_proto::h264;
use tapkvm_proto::yuv::{Colours, Picture};

const AU: u8 = b'A';
const RESET: u8 = b'R';
/// The answers: ready (`way \n name \n largest width \n largest height`), a picture
/// (width, height, NV12), no picture, an error, no (other) graphics chip.
const READY: u8 = b'y';
const PICTURE: u8 = b'p';
const NOTHING: u8 = b'n';
const ERROR: u8 = b'e';
const NONE_LEFT: u8 = b'z';

/// The largest H.264 picture of TapKVM.
pub(super) const LARGEST: (usize, usize) = (4096, 2304);
const LARGEST_PICTURE: usize = 8 + LARGEST.0 * LARGEST.1 * 3 / 2;
const LARGEST_AU: usize = 16 << 20;
const LARGEST_TEXT: usize = 1000;

/// A driver can take a long time to start (a chip that sleeps, a cold disk).
const OPEN_TIME: Duration = Duration::from_secs(10);
const ANSWER_TIME: Duration = Duration::from_secs(1);
/// How often to look if the other process ended.
const REAP_EVERY: Duration = Duration::from_millis(20);
/// More graphics chips than this are not tried on each way.
pub(super) const MOST_CHIPS: usize = 4;
/// The ways of this system, in this order. The later ones are for older chips and drivers, and
/// for ARM boards.
pub(super) const WAYS: &[&str] = if cfg!(windows) {
    &["Vulkan Video", "Direct3D 11"]
} else if cfg!(target_os = "macos") {
    &["VideoToolbox"]
} else {
    &["Vulkan Video", "VA-API", "V4L2"]
};

fn send(w: &mut impl Write, kind: u8, parts: &[&[u8]]) -> std::io::Result<()> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    w.write_all(&[&[kind][..], &(len as u32).to_le_bytes()].concat())?;
    parts.iter().try_for_each(|p| w.write_all(p))?;
    w.flush()
}

/// The next message into `buf`, and what it is. `most`: the longest that can be right.
fn receive(r: &mut impl Read, buf: &mut Vec<u8>, most: usize) -> std::io::Result<u8> {
    let mut head = [0; 5];
    r.read_exact(&mut head)?;
    let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > most {
        return Err(std::io::Error::other("a message that is too long"));
    }
    buf.resize(len, 0);
    r.read_exact(buf)?;
    Ok(head[0])
}

// ================================================================ in the other process

/// A graphics chip, as the other process uses it.
pub trait Chip {
    /// The way to the chip: `vulkan`, `d3d11`, `vaapi`, `v4l2` or `videotoolbox`.
    fn api(&self) -> &'static str;
    fn name(&self) -> String;
    fn largest(&self) -> (u32, u32);
    /// NV12 with no space between the rows.
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String>;
    fn reset(&mut self) -> Result<(), String>;
}

/// Answers the app until it closes the pipe.
pub fn serve(chip: Option<Result<Box<dyn Chip>, String>>, mut from: impl Read, mut to: impl Write) -> std::io::Result<()> {
    let mut chip = match chip {
        None => return send(&mut to, NONE_LEFT, &[]),
        Some(Err(e)) => return send(&mut to, ERROR, &[short(&e).as_bytes()]),
        Some(Ok(c)) => c,
    };
    let (w, h) = chip.largest();
    send(&mut to, READY, &[format!("{}\n{}\n{w}\n{h}", chip.api(), short(&chip.name()).replace('\n', " ")).as_bytes()])?;
    let mut buf = vec![];
    loop {
        let kind = match receive(&mut from, &mut buf, LARGEST_AU) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        let got = match kind {
            AU => chip.decode(&buf),
            RESET => chip.reset().map(|()| None),
            _ => return Err(std::io::Error::other("an unknown message")),
        };
        match got {
            Ok(Some(((w, h), nv12))) => send(&mut to, PICTURE, &[&(w as u32).to_le_bytes(), &(h as u32).to_le_bytes(), &nv12])?,
            Ok(None) => send(&mut to, NOTHING, &[])?,
            Err(e) => send(&mut to, ERROR, &[short(&e).as_bytes()])?,
        }
    }
}

fn short(s: &str) -> String {
    s.chars().take(200).collect()
}

/// `tapkvm-client video-decoder N`.
pub fn run(n: usize) -> std::io::Result<()> {
    let (way, pass_over) = (n / MOST_CHIPS, n % MOST_CHIPS);
    let chip = match way {
        #[cfg(all(any(target_os = "linux", windows), any(target_arch = "x86_64", target_arch = "aarch64")))]
        0 => super::vulkan_sys::open(pass_over),
        #[cfg(target_os = "macos")]
        0 => super::videotoolbox_sys::open(pass_over),
        #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
        1 => super::d3d11_sys::open(pass_over),
        #[cfg(target_os = "linux")]
        1 => super::vaapi_sys::open(pass_over),
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        2 => super::v4l2_sys::open(pass_over),
        _ => None,
    };
    serve(chip, std::io::stdin().lock(), std::io::stdout().lock())
}

// ================================================================ in the app

/// The two ends of the pipes, and how to end the other process.
pub struct Pipes {
    pub to: Box<dyn Write + Send>,
    pub from: Box<dyn Read + Send>,
    pub end: Box<dyn FnMut() + Send>,
    /// Waits for the process that ended.
    pub reap: Box<dyn FnOnce() + Send>,
}

/// Starts this program again for the graphics chip after the first `pass_over`.
pub fn spawn_self(pass_over: usize) -> std::io::Result<Pipes> {
    use std::process::{Command, Stdio};
    // On Linux also after an update replaced the file: the two always have the same version.
    let program = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { crate::update::program_path()? };
    pipes_of(Command::new(program).args(["video-decoder", &pass_over.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?)
}

pub(super) fn pipes_of(mut child: std::process::Child) -> std::io::Result<Pipes> {
    use std::sync::{Arc, Mutex};
    let (to, from) = (child.stdin.take(), child.stdout.take());
    let (Some(to), Some(from)) = (to, from) else { return Err(std::io::Error::other("no pipe")) };
    let child = Arc::new(Mutex::new(child));
    let ending = child.clone();
    Ok(Pipes {
        to: Box::new(to),
        from: Box::new(from),
        end: Box::new(move || {
            let _ = ending.lock().map(|mut c| c.kill());
        }),
        reap: Box::new(move || {
            // Not `wait`: it keeps the lock until the process ends, and a driver that hangs
            // must be ended meanwhile.
            while child.lock().is_ok_and(|mut c| matches!(c.try_wait(), Ok(None))) {
                std::thread::sleep(REAP_EVERY);
            }
        }),
    })
}

/// The message, its content, and a buffer for the answer.
type Question = (u8, Vec<u8>, Vec<u8>);
type Answer = std::io::Result<(u8, Vec<u8>)>;

/// The connection to the other process. A thread does the reading and writing, so a
/// driver that hangs can not stop the app.
pub(super) struct Link {
    ask: Option<mpsc::Sender<Question>>,
    answers: mpsc::Receiver<Answer>,
    end: Box<dyn FnMut() + Send>,
    spare: Vec<u8>,
}

impl Link {
    pub(super) fn new(p: Pipes) -> std::io::Result<Self> {
        let Pipes { mut to, mut from, end, reap } = p;
        let (ask, asked) = mpsc::channel::<Question>();
        let (tell, answers) = mpsc::channel();
        std::thread::Builder::new().name("tapkvm-gpu-pipe".into()).spawn(move || {
            let mut next = |mut buf: Vec<u8>| receive(&mut from, &mut buf, LARGEST_PICTURE).map(|k| (k, buf));
            // The first message comes without a question.
            let mut go_on = tell.send(next(vec![])).is_ok();
            while go_on && let Ok((kind, content, buf)) = asked.recv() {
                let answer = send(&mut to, kind, &[&content]).and_then(|()| next(buf));
                go_on = answer.is_ok();
                go_on &= tell.send(answer).is_ok();
            }
            drop(to);
            reap();
        })?;
        Ok(Self { ask: Some(ask), answers, end, spare: vec![] })
    }

    fn answer(&mut self, time: Duration) -> Result<(u8, Vec<u8>), String> {
        match self.answers.recv_timeout(time) {
            Ok(Ok(a)) => Ok(a),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => Err("the graphics driver stopped".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                (self.end)();
                Err("the graphics driver does not answer".into())
            }
        }
    }

    fn call(&mut self, kind: u8, content: &[u8]) -> Result<(u8, Vec<u8>), String> {
        let gone = || String::from("the graphics driver stopped");
        let buf = std::mem::take(&mut self.spare);
        self.ask.as_ref().ok_or_else(gone)?.send((kind, content.to_vec(), buf)).map_err(|_| gone())?;
        self.answer(ANSWER_TIME)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // First the end: a closed input lets the driver close, and it can hang there.
        (self.end)();
        self.ask = None;
    }
}

/// The graphics chip, as the app sees it.
struct Remote {
    link: Link,
    api: &'static str,
    name: String,
    largest: (u32, u32),
    claim: Claim,
    colours: Colours,
}

impl Remote {
    /// `Ok(None)`: there is no such graphics chip.
    fn connect(p: Pipes) -> Result<Option<Self>, String> {
        let mut link = Link::new(p).map_err(|e| e.to_string())?;
        let (kind, content) = link.answer(OPEN_TIME)?;
        let text = String::from_utf8_lossy(&content[..content.len().min(LARGEST_TEXT)]).into_owned();
        match kind {
            NONE_LEFT => Ok(None),
            ERROR => Err(text),
            READY => {
                let mut l = text.lines();
                let wrong = "an answer that is not right";
                let way = l.next().unwrap_or_default();
                let api = [VULKAN, VIDEO_TOOLBOX, D3D11, VAAPI, V4L2].into_iter().find(|a| *a == way).ok_or(wrong)?;
                let name = l.next().unwrap_or_default().to_string();
                let mut size = || l.next().and_then(|n| n.parse().ok()).ok_or(wrong);
                let largest = (size()?, size()?);
                Ok(Some(Self { link, api, name, largest, claim: Claim::default(), colours: Colours::default() }))
            }
            _ => Err("an answer that is not right".into()),
        }
    }

    /// The picture as NV12, in the buffer that comes back.
    fn nv12(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        let (kind, buf) = self.link.call(AU, &h264::low_delay(au, h264::Reader::Standard))?;
        match kind {
            PICTURE if buf.len() >= 8 => {
                let n = |i: usize| u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
                Ok(Some(((n(0), n(4)), buf)))
            }
            NOTHING => Ok(None),
            ERROR => Err(String::from_utf8_lossy(&buf[..buf.len().min(LARGEST_TEXT)]).into_owned()),
            _ => Err("an answer that is not right".into()),
        }
    }

    /// Exactly the pictures of OpenH264, and how fast.
    fn test(&mut self, clip: &TestClip, right: &[Vec<u8>]) -> Result<(), String> {
        for (au, right) in clip.aus.iter().zip(right) {
            match self.nv12(au)? {
                Some((size, buf)) if size == clip.size && buf[8..] == right[..] => self.link.spare = buf,
                Some(_) => return Err("its test pictures are wrong".into()),
                None => return Err("it gave no test picture".into()),
            }
        }
        self.reset()?;
        // The margin is for pictures that are harder than the test pictures.
        self.claim = Claim::measured(clip.time(self)?, 1.5, self.largest);
        self.reset()
    }
}

impl Decoder for Remote {
    fn id(&self) -> &'static str {
        self.api
    }
    fn label(&self) -> String {
        let way = match self.api {
            VIDEO_TOOLBOX => "VideoToolbox",
            D3D11 => "Direct3D 11",
            VAAPI => "VA-API",
            V4L2 => "V4L2",
            _ => "Vulkan Video",
        };
        format!("{way} ({})", self.name)
    }
    fn claim(&self) -> Claim {
        self.claim
    }
    fn decode(&mut self, au: &[u8], rgba: &mut Vec<u8>) -> Result<Option<Size>, String> {
        self.colours = h264::info(au).map_or(self.colours, |i| i.colours);
        let Some((size, buf)) = self.nv12(au)? else { return Ok(None) };
        // The limits come before the sizes are multiplied.
        let fits = size.0 <= LARGEST.0 && size.1 <= LARGEST.1;
        let good = fits && Picture::nv12(&buf[8..], size).is_some_and(|p| p.to_rgba(self.colours, rgba));
        self.link.spare = buf;
        if good { Ok(Some(size)) } else { Err("a picture of a wrong size".into()) }
    }
    fn reset(&mut self) -> Result<(), String> {
        match self.link.call(RESET, &[])? {
            (NOTHING, _) => Ok(()),
            (ERROR, e) => Err(String::from_utf8_lossy(&e[..e.len().min(LARGEST_TEXT)]).into_owned()),
            _ => Err("an answer that is not right".into()),
        }
    }
}

/// The first graphics chip that passes the test, else why there is none.
pub fn open(spawn: &dyn Fn(usize) -> std::io::Result<Pipes>) -> Result<Box<dyn Decoder>, String> {
    open_with(spawn, (1920, 1080))
}

pub(super) fn open_with(spawn: &dyn Fn(usize) -> std::io::Result<Pipes>, test: Size) -> Result<Box<dyn Decoder>, String> {
    let mut why: Vec<String> = vec![];
    let mut no = |e: String| {
        if !why.contains(&e) {
            why.push(e)
        }
    };
    let mut clip = None;
    let mut next = 0;
    while next < WAYS.len() * MOST_CHIPS {
        let n = next;
        next += 1;
        let mut chip = match spawn(n).map_err(|e| e.to_string()).and_then(Remote::connect) {
            Ok(Some(c)) => c,
            Ok(None) => {
                next = (n / MOST_CHIPS + 1) * MOST_CHIPS;
                continue;
            }
            Err(e) => {
                no(e);
                continue;
            }
        };
        let (clip, right) = match &clip {
            Some(c) => c,
            None => {
                let c = TestClip::new(test.0, test.1)?;
                let right = c.right()?;
                clip.insert((c, right))
            }
        };
        match chip.test(clip, right) {
            Ok(()) => {
                tracing::info!("video decoding: {}, {:?}", chip.label(), chip.claim);
                return Ok(Box::new(chip));
            }
            Err(e) => no(format!("{}: {e}", chip.name)),
        }
    }
    let why =
        if why.is_empty() { format!("no graphics chip with a driver that decodes H.264 ({})", WAYS.join(", ")) } else { why.join("; ") };
    tracing::info!("no hardware video decoding: {why}");
    Err(why)
}
