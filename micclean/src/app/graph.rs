use super::{AmaWindow, Handle, Level, Monitor, Tick, model};
use micclean::SR;
use micclean::fx::biquad::Coefs;
use micclean::fx::chain::{BlockCfg, GeqMode, Kind};
use micclean::fx::{geq, loudness};
use realfft::{RealFftPlanner, RealToComplex};
use slint::ComponentHandle;
use std::collections::hash_map::DefaultHasher;
use std::fmt::Write;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const FMIN: f64 = 20.0;
const FMAX: f64 = 20000.0;
pub const NFFT: usize = 4096;

pub struct Spectrum {
    buf: Vec<f32>,
    pos: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    win: Vec<f32>,
    inp: Vec<f32>,
    out: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    pub db: Vec<f32>,
    pub active: bool,
    populated: bool,
}

impl Spectrum {
    pub fn new() -> Spectrum {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(NFFT);
        let win = (0..NFFT)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / NFFT as f32).cos())
            .collect();
        Spectrum {
            buf: vec![0.0; NFFT],
            pos: 0,
            inp: fft.make_input_vec(),
            out: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            win,
            db: vec![-120.0; NFFT / 2 + 1],
            active: false,
            populated: false,
        }
    }

    pub fn reset(&mut self) {
        if self.populated {
            self.populated = false;
            self.pos = 0;
            self.buf.fill(0.0);
            self.db.fill(-120.0);
            self.active = false;
        }
    }

    pub fn push(&mut self, x: &[f32]) {
        if x.is_empty() {
            return;
        }
        let x = &x[x.len().saturating_sub(NFFT)..];
        let first = x.len().min(NFFT - self.pos);
        self.buf[self.pos..self.pos + first].copy_from_slice(&x[..first]);
        self.buf[..x.len() - first].copy_from_slice(&x[first..]);
        self.pos = (self.pos + x.len()) % NFFT;
        self.populated = true;
        if self.active || self.buf.iter().any(|&sample| sample != 0.) {
            self.update();
        }
    }

    /// Atualiza o espectro suavizado (sobe rápido, desce devagar).
    fn update(&mut self) {
        for i in 0..NFFT {
            self.inp[i] = self.buf[(self.pos + i) % NFFT] * self.win[i];
        }
        if self
            .fft
            .process_with_scratch(&mut self.inp, &mut self.out, &mut self.scratch)
            .is_err()
        {
            return;
        }
        let norm = 2.0 / (NFFT as f32 * 0.5);
        let mut active = false;
        for (d, c) in self.db.iter_mut().zip(&self.out) {
            let v = 20.0 * (c.norm() * norm + 1e-9).log10();
            *d = if v > *d { *d * 0.4 + v * 0.6 } else { *d * 0.88 + v * 0.12 };
            if *d > -119.5 {
                active = true;
            }
        }
        self.active = active;
    }

    fn at(&self, f: f64) -> f32 {
        let bin = f * NFFT as f64 / SR as f64;
        let i = bin.floor() as usize;
        let t = (bin - i as f64) as f32;
        let a = self.db.get(i).copied().unwrap_or(-120.0);
        let b = self.db.get(i + 1).copied().unwrap_or(a);
        a + (b - a) * t
    }
}

enum Precomputed<'a> {
    Preamp(f64),
    Filter(Coefs),
    Geq(&'a [(f64, f64)]),
    Loud(loudness::LoudCoefs, f64),
}

impl<'a> Precomputed<'a> {
    fn from_block(b: &'a BlockCfg, vol_db: f64, sr: f64) -> Option<Self> {
        match &b.kind {
            Kind::Preamp { gain_db } => Some(Self::Preamp(*gain_db)),
            Kind::Filter { p } => Some(Self::Filter(Coefs::new(p, sr))),
            Kind::GraphicEq { nodes, .. } => Some(Self::Geq(nodes)),
            Kind::Loudness {
                ref_level,
                ref_offset,
                attenuation,
            } => {
                let c = loudness::coefs(*ref_level, *ref_offset, *attenuation, vol_db, sr);
                let att_db = if c.neutral { 0.0 } else { 20.0 * c.att.log10() };
                Some(Self::Loud(c, att_db))
            }
            _ => None,
        }
    }

    fn gain_at(&self, f: f64, sr: f64) -> f64 {
        match self {
            Self::Preamp(g) => *g,
            Self::Filter(c) => c.gain_at(f, sr),
            Self::Geq(nodes) => geq::gain_at(nodes, f),
            Self::Loud(c, att_db) => {
                if c.neutral {
                    0.0
                } else {
                    c.ls.gain_at(f, sr) + c.hs.gain_at(f, sr) + *att_db
                }
            }
        }
    }
}

fn shapes_response(b: &BlockCfg) -> bool {
    matches!(
        b.kind,
        Kind::Preamp { .. } | Kind::Filter { .. } | Kind::GraphicEq { .. } | Kind::Loudness { .. }
    )
}

fn hash_shaping(blocks: &[BlockCfg]) -> u64 {
    let mut h = DefaultHasher::new();
    for b in blocks.iter().filter(|b| b.enabled && shapes_response(b)) {
        b.id.hash(&mut h);
        match &b.kind {
            Kind::Preamp { gain_db } => {
                0u8.hash(&mut h);
                gain_db.to_bits().hash(&mut h);
            }
            Kind::Filter { p } => {
                1u8.hash(&mut h);
                (p.kind as u8).hash(&mut h);
                p.freq.to_bits().hash(&mut h);
                p.gain.to_bits().hash(&mut h);
                p.width.to_bits().hash(&mut h);
                (p.width_kind as u8).hash(&mut h);
                p.corner.hash(&mut h);
            }
            Kind::GraphicEq { nodes, .. } => {
                2u8.hash(&mut h);
                nodes.len().hash(&mut h);
                for (f, g) in nodes {
                    f.to_bits().hash(&mut h);
                    g.to_bits().hash(&mut h);
                }
            }
            Kind::Loudness {
                ref_level,
                ref_offset,
                attenuation,
            } => {
                3u8.hash(&mut h);
                ref_level.to_bits().hash(&mut h);
                ref_offset.to_bits().hash(&mut h);
                attenuation.to_bits().hash(&mut h);
            }
            _ => {}
        }
    }
    h.finish()
}

// Eixo independente dos ganhos. Um arrasto de filtro não muda a escala horizontal.
#[derive(Default)]
struct Axis {
    freqs: Vec<f64>,
    tilt: Vec<f32>,
}

impl Axis {
    fn resize(&mut self, n: usize) {
        if self.freqs.len() == n + 1 {
            return;
        }
        self.freqs.clear();
        self.tilt.clear();
        for i in 0..=n {
            let f = FMIN * (FMAX / FMIN).powf(i as f64 / n as f64);
            self.freqs.push(f);
            self.tilt.push(3.0 * (f / 1000.0).log2() as f32);
        }
    }
}

#[derive(Default)]
pub struct Graph {
    axis: Axis,
    pub drag: Option<(u32, usize)>,
    handles: Vec<(u32, usize, f32, f32)>,
    range: f64,
    key: Option<(usize, bool, u64, u64, Option<u32>)>,
    path: String,
}
fn xpos(f: f64) -> f32 {
    ((f / FMIN).log10() / (FMAX / FMIN).log10()) as f32
}

fn path(out: &mut String, ys: impl Iterator<Item = f32>, n: usize) {
    out.clear();
    // Uma sequência horizontal precisa apenas dos dois extremos no SVG.
    let mut last = None;
    let mut points = ys.map(|y| (y * 1000.).round() as i32).enumerate().peekable();
    while let Some((i, y)) = points.next() {
        if last == Some(y) && points.peek().is_some_and(|&(_, next)| next == y) {
            continue;
        }
        let cmd = if i == 0 { 'M' } else { 'L' };
        let _ = write!(out, "{cmd}{} {y} ", (1000 * i + n / 2) / n);
        last = Some(y);
    }
}

impl Graph {
    pub fn init(ui: &AmaWindow) {
        ui.global::<Monitor>().set_ticks(model(
            [20., 50., 100., 200., 500., 1000., 2000., 5000., 10000., 20000.]
                .into_iter()
                .map(|f| Tick {
                    pos: xpos(f),
                    label: if f >= 1000. {
                        format!("{}k", f / 1000.).into()
                    } else {
                        format!("{f}").into()
                    },
                })
                .collect(),
        ));
    }
    pub fn invalidate(&mut self) {
        self.key = None;
    }
    pub fn draw(&mut self, ui: &AmaWindow, blocks: &[BlockCfg], sel: Option<u32>, vol_db: f64, spec: Option<&Spectrum>) {
        let mon = ui.global::<Monitor>();
        let n = (ui.get_graph_width() as usize / 2).clamp(64, 4096);
        self.axis.resize(n);
        let freqs = &self.axis.freqs;
        if let Some(s) = spec {
            if s.active && s.db.iter().any(|&d| d > -100.) {
                path(
                    &mut self.path,
                    freqs
                        .iter()
                        .enumerate()
                        .map(|(i, &f)| -(s.at(f) + self.axis.tilt[i]).clamp(-90., 0.) / 90.),
                    n,
                );
                self.path.push_str("L1000 1000 L0 1000 Z");
                mon.set_signal(self.path.as_str().into());
            } else {
                mon.set_signal(Default::default());
            }
        }
        if !mon.get_curve() {
            return;
        }
        let bypass = mon.get_bypass();
        let key = (n, bypass, vol_db.to_bits(), hash_shaping(blocks), sel);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let sr = SR as f64;
        let total: Vec<f64> = if bypass {
            vec![0.0; freqs.len()]
        } else {
            let pre: Vec<Precomputed> = blocks
                .iter()
                .filter(|b| b.enabled && shapes_response(b))
                .filter_map(|b| Precomputed::from_block(b, vol_db, sr))
                .collect();
            freqs.iter().map(|&f| pre.iter().map(|pr| pr.gain_at(f, sr)).sum()).collect()
        };
        let peak = total.iter().fold(0.0f64, |m, g| m.max(g.abs()));
        let range = [12.0, 18.0, 24.0, 36.0, 48.0]
            .into_iter()
            .find(|&v| peak <= v - 1.0)
            .unwrap_or(60.0);

        self.range = range;
        mon.set_range(range as f32);
        let ypos = |g: f64| 0.5 - (g / range) as f32 * 0.5;
        path(&mut self.path, total.into_iter().map(ypos), n);
        mon.set_response(self.path.as_str().into());
        if let Some(pre) = sel
            .and_then(|id| blocks.iter().find(|b| b.id == id))
            .and_then(|b| Precomputed::from_block(b, vol_db, sr))
        {
            path(&mut self.path, freqs.iter().map(|&f| ypos(pre.gain_at(f, sr))), n);
            mon.set_selection(self.path.as_str().into());
        } else {
            mon.set_selection(Default::default());
        }
        self.handles.clear();
        let mut dots = vec![];
        for b in blocks {
            let mut add = |i: usize, f: f64, g: f64, tip: String| {
                let (x, y) = (xpos(f), ypos(g));
                self.handles.push((b.id, i, x, y));
                dots.push(Handle {
                    x,
                    y,
                    on: b.enabled,
                    hot: Some(b.id) == sel,
                    tip: tip.into(),
                });
            };
            match &b.kind {
                Kind::Filter { p } => {
                    let g = if p.kind.has_gain() { p.gain } else { 0. };
                    let tip = if p.kind.has_gain() {
                        format!("{} {} {g:+.1} dB  {:?} {:.2}", p.kind.label(), hz(p.freq), p.width_kind, p.width)
                    } else {
                        format!("{} {}  {:?} {:.2}", p.kind.label(), hz(p.freq), p.width_kind, p.width)
                    };
                    add(0, p.freq, g, tip)
                }
                Kind::GraphicEq { nodes, .. } if sel == Some(b.id) => {
                    for (i, &(f, g)) in nodes.iter().enumerate() {
                        if (FMIN..=FMAX).contains(&f) {
                            add(i, f, g, format!("{} {g:+.1} dB", hz(f)))
                        }
                    }
                }
                _ => {}
            }
        }
        mon.set_handles(model(dots));
    }
    pub fn edit(
        &mut self,
        event: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        blocks: &mut [BlockCfg],
        sel: &mut Option<u32>,
    ) -> Option<(u32, bool)> {
        if event == "up" {
            self.drag = None;
            return None;
        }
        if !x.is_finite() || !y.is_finite() || w <= 0. || h <= 0. {
            return None;
        }
        let near = self
            .handles
            .iter()
            .map(|&(id, i, a, b)| ((id, i), ((x - a) * w).hypot((y - b) * h)))
            .filter(|v| v.1 < 11.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0);
        if event == "down" {
            self.drag = near;
            if let Some((id, _)) = near {
                *sel = Some(id);
            }
            return None;
        }
        let (id, i) = match event {
            "drag" => self.drag?,
            "add" => ((*sel)?, 0),
            _ => near?,
        };
        let b = blocks.iter_mut().find(|b| b.id == id)?;
        let f = ((FMIN * (FMAX / FMIN).powf(x.clamp(0., 1.) as f64)) * 10.).round() / 10.;
        let g = ((1. - 2. * y.clamp(0., 1.) as f64) * self.range * 10.).round() / 10.;
        match &mut b.kind {
            Kind::Filter { p } => {
                match event {
                    "drag" => {
                        p.freq = f;
                        if p.kind.has_gain() {
                            p.gain = g;
                        }
                    }
                    "plus" | "minus" => {
                        let width = if p.width > 0. { p.width } else { 0.707 };
                        p.width = ((width * if event == "plus" { 1.1 } else { 1. / 1.1 }).clamp(0.05, 40.) * 1000.).round() / 1000.;
                    }
                    _ => return None,
                }
                Some((id, false))
            }
            Kind::GraphicEq { nodes, mode } => {
                let free = *mode == GeqMode::Free;
                match event {
                    "add" if free => {
                        nodes.push((f, g));
                        *nodes = geq::sorted(nodes);
                    }
                    "remove" if free && nodes.len() > 1 && i < nodes.len() => {
                        nodes.remove(i);
                    }
                    "drag" => {
                        let point = nodes.get_mut(i)?;
                        point.1 = g;
                        if free {
                            point.0 = f;
                            let mut cur = i;
                            while cur > 0 && nodes[cur].0 < nodes[cur - 1].0 {
                                nodes.swap(cur, cur - 1);
                                cur -= 1;
                            }
                            while cur + 1 < nodes.len() && nodes[cur].0 > nodes[cur + 1].0 {
                                nodes.swap(cur, cur + 1);
                                cur += 1;
                            }
                            self.drag = Some((id, cur));
                        }
                    }
                    _ => return None,
                }
                Some((id, true))
            }
            _ => None,
        }
    }
}
pub fn hz(f: f64) -> String {
    if f >= 1000.0 {
        format!("{:.2} kHz", f / 1000.0).replace(".00 ", " ")
    } else {
        format!("{f:.0} Hz")
    }
}

pub struct Meter {
    level: f32,
    hold: f32,
    hold_t: f64,
}

impl Meter {
    pub fn new() -> Meter {
        Meter {
            level: -90.0,
            hold: -90.0,
            hold_t: 0.0,
        }
    }

    pub fn feed(&mut self, peak: f32, now: f64, dt: f32) {
        let db = 20.0 * (peak + 1e-9).log10();
        self.level = if db > self.level { db } else { (self.level - 30.0 * dt).max(db) };
        if db >= self.hold || now - self.hold_t > 1.5 {
            self.hold = db;
            self.hold_t = now;
        }
    }

    pub fn reading(&self, previous: Level) -> Level {
        Level {
            level: self.level,
            hold: self.hold,
            text: if previous.hold == self.hold && !previous.text.is_empty() {
                previous.text
            } else if self.hold <= -89.0 {
                "-inf".into()
            } else {
                format!("{:.1} dB", self.hold).into()
            },
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_keeps_steps_and_endpoints() {
        let mut svg = String::new();
        path(&mut svg, [0., 0., 0., 0.5, 0.5, 0.5].into_iter(), 5);
        assert_eq!(svg, "M0 0 L400 0 L600 500 L1000 500 ");
    }

    #[test]
    fn silence_stays_idle_and_recovers() {
        let mut s = Spectrum::new();
        s.push(&[0.; NFFT]);
        assert!(!s.active);
        s.push(&[0.5; 480]);
        assert!(s.active);
        for _ in 0..60 {
            s.push(&[0.; 480]);
        }
        assert!(!s.active);
    }

    #[test]
    fn cached_axis_preserves_pixel_positions_and_tilt() {
        let mut axis = Axis::default();
        for width in [670.0, 671.0, 1220.5, 256.0] {
            let n = (width as usize / 2).max(64);
            axis.resize(n);
            assert_eq!(axis.freqs.len(), n + 1);
            for i in 0..=n {
                let f = FMIN * (FMAX / FMIN).powf(i as f64 / n as f64);
                assert_eq!(
                    577.0 + width * xpos(axis.freqs[i]),
                    577.0 + width * ((f / FMIN).log10() / (FMAX / FMIN).log10()) as f32
                );
                assert_eq!(axis.tilt[i], 3.0 * (f / 1000.0).log2() as f32);
            }
        }
    }

    #[test]
    fn spectrum_keeps_latest_window_across_wrap_and_resets() {
        let mut spectrum = Spectrum::new();
        let data: Vec<_> = (0..NFFT * 2).map(|i| (i as f32 * 0.04).sin()).collect();
        for chunk in data.chunks(480) {
            spectrum.push(chunk);
        }
        assert_eq!(spectrum.buf, data[NFFT..]);
        assert!(spectrum.active);
        spectrum.reset();
        assert!(!spectrum.active);
        assert_eq!(spectrum.pos, 0);
        assert!(spectrum.db.iter().all(|v| *v == -120.0));
        assert!(spectrum.buf.iter().all(|v| *v == 0.0));
    }
}
