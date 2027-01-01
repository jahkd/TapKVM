//! What a video chip must know about each picture of an H.264 stream (ITU-T H.264): its slices,
//! and the earlier pictures that it uses. VA-API leaves this work to the app.
//!
//! It reads what the encoders of a box make: whole pictures in 4:2:0 with 8 bits, I and P
//! slices. For all else there is an error, and the app decodes in software.

/// A stream that this file does not read.
type Result<T> = std::result::Result<T, String>;

fn no<T>(what: &str) -> Result<T> {
    Err(format!("the stream has {what}"))
}

/// Reads bits. The input has no emulation prevention bytes.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn u(&mut self, n: u32) -> Result<u32> {
        (0..n).try_fold(0u32, |v, _| {
            let byte = self.data.get(self.at / 8).ok_or("the stream is cut off")?;
            let bit = byte >> (7 - self.at % 8) & 1;
            self.at += 1;
            Ok(v << 1 | u32::from(bit))
        })
    }
    fn flag(&mut self) -> Result<bool> {
        Ok(self.u(1)? == 1)
    }
    fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return no("a number that is too long");
            }
        }
        Ok((1u32 << zeros) - 1 + self.u(zeros)?)
    }
    fn se(&mut self) -> Result<i32> {
        let v = self.ue()?;
        let half = (v / 2 + v % 2) as i32;
        Ok(if v % 2 == 1 { half } else { -half })
    }
    /// A number that must not be larger than `most`.
    fn up_to(&mut self, most: u32) -> Result<u32> {
        match self.ue()? {
            v if v <= most => Ok(v),
            _ => no("a number that is too large"),
        }
    }
    fn small(&mut self) -> Result<i8> {
        i8::try_from(self.se()?).or_else(|_| no("a number that is too large"))
    }
    /// More than the stop bit is left.
    fn more(&self) -> bool {
        let last = self.data.iter().rposition(|b| *b != 0).map_or(0, |i| i * 8 + 7 - self.data[i].trailing_zeros() as usize);
        self.at < last
    }
}

/// Without the bytes that keep a start code out of the content.
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// In blocks of 16 pixels.
    pub width: u32,
    pub height: u32,
    /// Where the visible part starts, and its size.
    pub at: (usize, usize),
    pub visible: (usize, usize),
    pub frame_num_bits: u32,
    /// 0 or 2.
    pub poc_type: u32,
    pub poc_bits: u32,
    pub most_refs: u32,
    pub gaps: bool,
    pub direct_8x8: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pps {
    sps: u32,
    pub cabac: bool,
    pub poc_present: bool,
    refs: u32,
    pub init_qp: i8,
    pub init_qs: i8,
    pub chroma_qp: [i8; 2],
    pub deblocking: bool,
    pub constrained_intra: bool,
    pub redundant: bool,
    pub transform_8x8: bool,
}

impl Sps {
    fn read(rbsp: &[u8]) -> Result<(u32, Self)> {
        let mut b = Bits { data: rbsp, at: 8 };
        let profile = b.u(8)?;
        b.u(16)?;
        let id = b.up_to(31)?;
        if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile)
            && (b.ue()? != 1 || b.ue()? != 0 || b.ue()? != 0)
        {
            return no("colours that are not 4:2:0 with 8 bits");
        } else if profile >= 100 && (b.flag()? || b.flag()?) {
            return no("scaling lists");
        }
        let frame_num_bits = b.up_to(12)? + 4;
        let poc_type = b.up_to(2)?;
        let poc_bits = match poc_type {
            0 => b.up_to(12)? + 4,
            1 => return no("an order of pictures of type 1"),
            _ => 0,
        };
        let most_refs = b.up_to(16)?;
        let gaps = b.flag()?;
        // 4096 pixels.
        let (width, height) = (b.up_to(255)? + 1, b.up_to(255)? + 1);
        if !b.flag()? {
            return no("fields");
        }
        let direct_8x8 = b.flag()?;
        let crop = if b.flag()? { [b.ue()?, b.ue()?, b.ue()?, b.ue()?] } else { [0; 4] };
        let [left, right, top, bottom] = crop.map(|c| c as usize * 2);
        let (w, h) = (width as usize * 16, height as usize * 16);
        let (Some(vw), Some(vh)) = (w.checked_sub(left + right), h.checked_sub(top + bottom)) else {
            return no("a wrong size");
        };
        let sps =
            Self { width, height, at: (left, top), visible: (vw, vh), frame_num_bits, poc_type, poc_bits, most_refs, gaps, direct_8x8 };
        Ok((id, sps))
    }
}

impl Pps {
    fn read(rbsp: &[u8]) -> Result<(u32, Self)> {
        let mut b = Bits { data: rbsp, at: 8 };
        let (id, sps) = (b.up_to(255)?, b.up_to(31)?);
        let (cabac, poc_present) = (b.flag()?, b.flag()?);
        if b.ue()? != 0 {
            return no("groups of slices");
        }
        let refs = b.up_to(31)? + 1;
        b.up_to(31)?;
        // The second one is for B slices, and those are refused.
        if b.flag()? {
            return no("weighted prediction");
        }
        b.u(2)?;
        let (init_qp, init_qs, chroma) = (b.small()?, b.small()?, b.small()?);
        let (deblocking, constrained_intra, redundant) = (b.flag()?, b.flag()?, b.flag()?);
        let (mut transform_8x8, mut second) = (false, chroma);
        if b.more() {
            transform_8x8 = b.flag()?;
            if b.flag()? {
                return no("scaling lists");
            }
            second = b.small()?;
        }
        let chroma_qp = [chroma, second];
        let pps =
            Self { sps, cabac, poc_present, refs, init_qp, init_qs, chroma_qp, deblocking, constrained_intra, redundant, transform_8x8 };
        Ok((id, pps))
    }
}

/// How a slice changes the order of its references: a distance back or forward, or a long-term number.
#[derive(Debug, Clone, Copy)]
enum Move {
    Back(u32),
    Forward(u32),
    Long(u32),
}

/// What becomes of the references after the picture.
#[derive(Debug, Clone)]
enum Marking {
    Window,
    Idr { long: bool },
    Commands(Vec<Command>),
}

#[derive(Debug, Clone, Copy)]
enum Command {
    ForgetShort(u32),
    ForgetLong(u32),
    MakeLong(u32, u32),
    MostLong(u32),
    ForgetAll,
    CurrentLong(u32),
}

#[derive(Debug, Clone)]
struct Header {
    first_mb: u32,
    intra: bool,
    frame_num: u32,
    idr: bool,
    reference: bool,
    poc_lsb: u32,
    poc_delta: i32,
    refs: usize,
    moves: Vec<Move>,
    marking: Marking,
    cabac_init: u8,
    qp_delta: i8,
    deblocking: [i8; 3],
    /// How many bits the header has, with the byte of the NAL unit.
    bits: usize,
}

/// A picture that later ones can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    /// The place of the picture in the memory of the chip.
    pub surface: usize,
    pub frame_num: u32,
    pub poc: [i32; 2],
    pub long: Option<u32>,
}

/// One slice, for the chip.
#[derive(Debug, Clone)]
pub struct Slice {
    /// The NAL unit in the access unit.
    pub nal: std::ops::Range<usize>,
    pub bits: usize,
    pub first_mb: u32,
    pub intra: bool,
    pub refs: Vec<Reference>,
    /// How many references the slice names. Some of them can be missing.
    pub active: usize,
    pub cabac_init: u8,
    pub qp_delta: i8,
    /// Off or how, and the two strengths.
    pub deblocking: [i8; 3],
}

/// One picture, for the chip.
#[derive(Debug, Clone)]
pub struct Picture {
    pub sps: Sps,
    pub pps: Pps,
    pub surface: usize,
    pub frame_num: u32,
    pub poc: [i32; 2],
    pub reference: bool,
    pub refs: Vec<Reference>,
    pub slices: Vec<Slice>,
}

/// The state of a stream.
#[derive(Default)]
pub struct Stream {
    sps: std::collections::HashMap<u32, Sps>,
    pps: std::collections::HashMap<u32, Pps>,
    refs: Vec<Reference>,
    /// Of the pictures in `refs`, in blocks.
    size: (u32, u32),
    /// Of the last reference picture (type 0), or of the last picture (type 2).
    poc_msb: i32,
    poc_lsb: i32,
    frame_num: u32,
    frame_num_offset: i32,
}

impl Stream {
    /// The picture of an access unit. `None`: there is no picture in it.
    pub fn picture(&mut self, au: &[u8]) -> Result<Option<Picture>> {
        let mut slices: Vec<(std::ops::Range<usize>, Header)> = vec![];
        let mut now = None;
        for range in tapkvm_proto::h264::nals(au) {
            let nal = &au[range.clone()];
            let Some(&head) = nal.first() else { continue };
            match head & 31 {
                7 => {
                    let (id, s) = Sps::read(&unescape(nal))?;
                    self.sps.insert(id, s);
                }
                8 => {
                    let (id, p) = Pps::read(&unescape(nal))?;
                    self.pps.insert(id, p);
                }
                1 | 5 => {
                    // The header is short: not all of a large slice is copied.
                    let (header, s, p) = self.header(&unescape(&nal[..nal.len().min(512)]))?;
                    if let Some(h) = header {
                        now = Some((s, p));
                        slices.push((range, h));
                    }
                }
                2..=4 => return no("parts of slices"),
                _ => {}
            }
        }
        let (Some((sps, pps)), Some((_, first))) = (now, slices.first()) else { return Ok(None) };
        let first = first.clone();
        if slices.iter().any(|(_, h)| h.frame_num != first.frame_num || h.idr != first.idr) {
            return no("more than one picture in an access unit");
        }
        let size = (sps.width, sps.height);
        if slices.iter().any(|(_, h)| h.first_mb >= size.0 * size.1) {
            return no("a slice outside the picture");
        }
        // Pictures of another size are gone, with or without a keyframe.
        if std::mem::replace(&mut self.size, size) != size || first.idr {
            self.refs.clear();
        }
        let poc = self.poc(&sps, &first);
        let surface = (0..).find(|s| self.refs.iter().all(|r| r.surface != *s)).unwrap_or(0);
        let refs = self.refs.clone();
        let all = slices.into_iter().map(|(nal, h)| {
            let (refs, active) = if h.intra { (vec![], 0) } else { (self.list(&sps, &h)?, h.refs) };
            let Header { bits, first_mb, intra, cabac_init, qp_delta, deblocking, .. } = h;
            Ok(Slice { nal, bits, first_mb, intra, refs, active, cabac_init, qp_delta, deblocking })
        });
        let slices = all.collect::<Result<Vec<_>>>()?;
        let picture = Picture { surface, frame_num: first.frame_num, poc, reference: first.reference, refs, slices, pps, sps };
        self.mark(&picture, &first);
        Ok(Some(picture))
    }

    /// `None` as the header: a copy of a slice that is there already.
    fn header(&self, rbsp: &[u8]) -> Result<(Option<Header>, Sps, Pps)> {
        let mut b = Bits { data: rbsp, at: 0 };
        let head = b.u(8)?;
        let (idr, reference) = (head & 31 == 5, head >> 5 & 3 != 0);
        let first_mb = b.ue()?;
        let kind = b.up_to(9)? % 5;
        let intra = match kind {
            0 => false,
            2 => true,
            _ => return no("slices that are not I or P"),
        };
        let pps = self.pps.get(&b.ue()?).ok_or("the stream has no PPS")?;
        let sps = self.sps.get(&pps.sps).ok_or("the stream has no SPS")?;
        let frame_num = b.u(sps.frame_num_bits)?;
        if idr {
            b.ue()?;
        }
        let (mut poc_lsb, mut poc_delta) = (0, 0);
        if sps.poc_type == 0 {
            poc_lsb = b.u(sps.poc_bits)?;
            if pps.poc_present {
                poc_delta = b.se()?;
            }
        }
        let copy = pps.redundant && b.ue()? != 0;
        let (mut refs, mut moves) = (pps.refs, vec![]);
        if !intra {
            if b.flag()? {
                refs = b.up_to(31)? + 1;
            }
            if b.flag()? {
                loop {
                    moves.push(match b.up_to(3)? {
                        0 => Move::Back(b.ue()?),
                        1 => Move::Forward(b.ue()?),
                        2 => Move::Long(b.ue()?),
                        _ => break,
                    });
                    if moves.len() > 33 {
                        return no("too many changes of the references");
                    }
                }
            }
        }
        let mut marking = Marking::Window;
        if reference && idr {
            b.flag()?;
            marking = Marking::Idr { long: b.flag()? };
        } else if reference && b.flag()? {
            let mut all = vec![];
            loop {
                all.push(match b.up_to(6)? {
                    1 => Command::ForgetShort(b.ue()?),
                    2 => Command::ForgetLong(b.ue()?),
                    3 => Command::MakeLong(b.ue()?, b.ue()?),
                    4 => Command::MostLong(b.ue()?),
                    5 => Command::ForgetAll,
                    6 => Command::CurrentLong(b.ue()?),
                    _ => break,
                });
                if all.len() > 64 {
                    return no("too many changes of the references");
                }
            }
            marking = Marking::Commands(all);
        }
        let cabac_init = if pps.cabac && !intra { b.up_to(2)? as u8 } else { 0 };
        let qp_delta = b.small()?;
        let mut deblocking = [0; 3];
        if pps.deblocking {
            deblocking[0] = b.up_to(2)? as i8;
            if deblocking[0] != 1 {
                (deblocking[1], deblocking[2]) = (b.small()?, b.small()?);
            }
        }
        let refs = refs as usize;
        let h = Header {
            first_mb,
            intra,
            frame_num,
            idr,
            reference,
            poc_lsb,
            poc_delta,
            refs,
            moves,
            marking,
            cabac_init,
            qp_delta,
            deblocking,
            bits: b.at,
        };
        Ok(((!copy).then_some(h), sps.clone(), pps.clone()))
    }

    /// The place of the picture in the order of output (8.2.1).
    fn poc(&mut self, sps: &Sps, h: &Header) -> [i32; 2] {
        if sps.poc_type == 0 {
            if h.idr {
                (self.poc_msb, self.poc_lsb) = (0, 0);
            }
            let (lsb, most) = (h.poc_lsb as i32, 1 << sps.poc_bits);
            let msb = if lsb < self.poc_lsb && self.poc_lsb - lsb >= most / 2 {
                self.poc_msb.wrapping_add(most)
            } else if lsb > self.poc_lsb && lsb - self.poc_lsb > most / 2 {
                self.poc_msb.wrapping_sub(most)
            } else {
                self.poc_msb
            };
            if h.reference {
                (self.poc_msb, self.poc_lsb) = (msb, lsb);
            }
            let top = msb.wrapping_add(lsb);
            return [top, top.wrapping_add(h.poc_delta)];
        }
        if h.idr {
            self.frame_num_offset = 0;
        } else if self.frame_num > h.frame_num {
            self.frame_num_offset = self.frame_num_offset.wrapping_add(1 << sps.frame_num_bits);
        }
        self.frame_num = h.frame_num;
        let twice = self.frame_num_offset.wrapping_add(h.frame_num as i32).wrapping_mul(2);
        [if h.idr { 0 } else { twice.wrapping_sub(i32::from(!h.reference)) }; 2]
    }

    /// `FrameNumWrap`, which is `PicNum` for whole pictures.
    fn number(sps: &Sps, r: &Reference, now: u32) -> i32 {
        r.frame_num as i32 - if r.frame_num > now { 1 << sps.frame_num_bits } else { 0 }
    }

    /// The references of a P slice in their order (8.2.4).
    fn list(&self, sps: &Sps, h: &Header) -> Result<Vec<Reference>> {
        let number = |r: &Reference| Self::number(sps, r, h.frame_num);
        let (mut short, mut long): (Vec<_>, Vec<_>) = self.refs.iter().copied().partition(|r| r.long.is_none());
        short.sort_by_key(|r| std::cmp::Reverse(number(r)));
        long.sort_by_key(|r| r.long);
        let mut list: Vec<Reference> = short.into_iter().chain(long).take(h.refs).collect();
        let most = 1i64 << sps.frame_num_bits;
        let mut last = i64::from(h.frame_num);
        for (at, m) in h.moves.iter().enumerate() {
            last = match *m {
                Move::Back(d) => (last - i64::from(d) - 1).rem_euclid(most),
                Move::Forward(d) => (last + i64::from(d) + 1).rem_euclid(most),
                Move::Long(_) => last,
            };
            let wanted = match *m {
                Move::Long(n) => self.refs.iter().copied().find(|r| r.long == Some(n)),
                _ => {
                    let n = if last > i64::from(h.frame_num) { last - most } else { last };
                    self.refs.iter().copied().find(|r| r.long.is_none() && i64::from(number(r)) == n)
                }
            };
            let wanted = wanted.ok_or("the stream uses a picture that is not there")?;
            let at = at.min(list.len());
            let rest: Vec<_> = list.split_off(at).into_iter().filter(|r| r.surface != wanted.surface).collect();
            list.push(wanted);
            list.extend(rest);
            list.truncate(h.refs);
        }
        if list.is_empty() {
            return no("a picture that needs an earlier one, which is not there");
        }
        Ok(list)
    }

    /// What stays as a reference after this picture (8.2.5).
    fn mark(&mut self, p: &Picture, h: &Header) {
        if !p.reference {
            return;
        }
        let mut new = Reference { surface: p.surface, frame_num: p.frame_num, poc: p.poc, long: None };
        let short = |sps: &Sps, r: &Reference, back: u32| {
            r.long.is_none() && i64::from(Self::number(sps, r, h.frame_num)) == i64::from(h.frame_num) - i64::from(back) - 1
        };
        match &h.marking {
            Marking::Idr { long } => new.long = long.then_some(0),
            Marking::Window => {}
            Marking::Commands(all) => {
                for c in all {
                    match *c {
                        Command::ForgetShort(back) => self.refs.retain(|r| !short(&p.sps, r, back)),
                        Command::ForgetLong(n) => self.refs.retain(|r| r.long != Some(n)),
                        Command::MakeLong(back, n) => {
                            self.refs.retain(|r| r.long != Some(n));
                            if let Some(r) = self.refs.iter_mut().find(|r| short(&p.sps, r, back)) {
                                r.long = Some(n);
                            }
                        }
                        Command::MostLong(n) => self.refs.retain(|r| r.long.is_none_or(|l| l < n)),
                        Command::ForgetAll => {
                            self.refs.clear();
                            // As after an IDR picture.
                            let low = new.poc[0].min(new.poc[1]);
                            new.poc = new.poc.map(|v| v.wrapping_sub(low));
                            (new.frame_num, self.frame_num, self.frame_num_offset) = (0, 0, 0);
                            (self.poc_msb, self.poc_lsb) = (0, new.poc[0]);
                        }
                        Command::CurrentLong(n) => {
                            self.refs.retain(|r| r.long != Some(n));
                            new.long = Some(n);
                        }
                    }
                }
            }
        }
        // The oldest one goes. Also after a command, so a wrong stream can not fill the memory.
        while self.refs.len() >= p.sps.most_refs.max(1) as usize {
            let oldest =
                (0..self.refs.len()).min_by_key(|i| (self.refs[*i].long.is_some(), Self::number(&p.sps, &self.refs[*i], h.frame_num)));
            self.refs.remove(oldest.unwrap_or(0));
        }
        self.refs.push(new);
    }
}
