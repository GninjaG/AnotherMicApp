//! Controle do áudio na thread principal. Independente da biblioteca gráfica.
pub mod presets;
pub mod storage;

use micclean::config::{Config, Devices};
use micclean::dsp::build_chain;
use micclean::engine::Engine;
use micclean::fx::biquad::Coefs;
use micclean::fx::chain::{BlockCfg, Builder, Cmd, Kind, Preset, db};
use micclean::fx::{loudness, vst::VstPlugin};
use micclean::stats::AtomicF64;
use micclean::{SR, log};
use presets::Store;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Estado lido pela thread de controle (volume do Windows para o Loudness correction).
#[derive(Default)]
pub struct Shared {
    pub loud: Mutex<Vec<(u32, f64, f64, f64)>>,
    pub vol_db: AtomicF64,
    pub stop: AtomicBool,
}

pub fn ctl_thread(engine: Arc<Engine>, sh: Arc<Shared>, mut volume: impl FnMut() -> Option<f64>) {
    let mut last = f64::NAN;
    while !sh.stop.load(Relaxed) {
        engine.collect();
        let has_loud = !sh.loud.lock().unwrap().is_empty();
        if has_loud {
            if let Some(v) = volume() {
                if !(v - last).abs().le(&0.05) {
                    last = v;
                    sh.vol_db.set(v);
                    for &(id, a, b, c) in sh.loud.lock().unwrap().iter() {
                        engine.send(Cmd::Loud(id, loudness::coefs(a, b, c, v, SR as f64)));
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

pub struct Boot {
    pub cfg: Config,
    pub cfg_path: PathBuf,
    pub base: PathBuf,
    pub engine: Arc<Engine>,
    pub shared: Arc<Shared>,
    pub store: Store,
    pub preset: Preset,
    pub vst: BTreeMap<u32, Arc<VstPlugin>>,
    pub errs: Vec<(u32, String)>,
    pub start_hidden: bool,
}

pub struct Backend {
    base: PathBuf,
    engine: Arc<Engine>,
    shared: Arc<Shared>,
    pub store: Store,
    pub preset: Preset,
    pub vst: BTreeMap<u32, Arc<VstPlugin>>,
    pub errs: BTreeMap<u32, String>,
    /// VSTs fora da cadeia: a thread de áudio ainda pode ter uma cópia; liberados aqui, na thread da janela.
    retired: Vec<(f64, Arc<VstPlugin>)>,
    dirty_preset: Option<f64>,
    pending: BTreeMap<u32, f64>,
    pub last_t: f64,
}

impl Backend {
    pub fn new(b: Boot) -> (Self, Config, PathBuf) {
        let backend = Self {
            base: b.base,
            engine: b.engine,
            shared: b.shared,
            store: b.store,
            preset: b.preset,
            vst: b.vst,
            errs: b.errs.into_iter().collect(),
            dirty_preset: None,
            retired: Vec::new(),
            pending: BTreeMap::new(),
            last_t: 0.0,
        };
        backend.share_loud();
        (backend, b.cfg, b.cfg_path)
    }

    pub fn spectrum(&self, enabled: bool, dst: &mut [f32]) -> usize {
        self.engine.read_spectrum(enabled, dst)
    }

    pub fn volume_db(&self) -> f64 {
        self.shared.vol_db.get()
    }

    pub fn set_devices(&self, devices: Devices) {
        self.engine.set_devices(devices);
    }
    pub fn set_monitor(&self, on: bool) {
        self.engine.set_monitor(on);
    }
    pub fn set_monitor_gain(&self, db: f64) {
        self.stats().monitor_gain.set(10f64.powf(db / 20.0));
    }
    pub fn set_low_latency(&self, on: bool) {
        self.stats().low_latency.store(on, Relaxed);
    }

    pub fn shutdown(&self) {
        self.shared.stop.store(true, Relaxed);
        self.engine.stop();
        self.engine.collect();
    }

    pub fn toggle(&self, which: u8) {
        let st = &self.engine.stats;
        let a = if which == 0 { &st.mute } else { &st.bypass };
        let v = !a.load(Relaxed);
        a.store(v, Relaxed);
        log!(
            "{}: {}",
            if which == 0 { "mutar" } else { "bypass" },
            if v { "ligado" } else { "desligado" }
        );
    }

    pub fn begin_frame(&mut self, now: f64) {
        self.last_t = now;
        self.engine.collect();
        self.retired.retain(|(t, p)| now - *t < 2.0 || Arc::strong_count(p) > 1);
    }

    pub fn schedule_rebuild(&mut self, id: u32) {
        self.pending.entry(id).or_insert(self.last_t);
        self.touch();
    }

    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.dirty_preset.is_some() || self.pending() || !self.retired.is_empty()
    }

    pub fn service(&mut self) -> Vec<String> {
        let mut failures = Vec::new();
        if !self.vst.is_empty() {
            let mut changed = false;
            for block in &mut self.preset.blocks {
                let Some(plugin) = self.vst.get(&block.id) else { continue };
                if block.enabled && plugin.failed.load(Relaxed) {
                    block.enabled = false;
                    self.engine.send(Cmd::Enable(block.id, false));
                    failures.push(plugin.name.clone());
                    changed = true;
                }
                changed |= plugin.changed.swap(false, Relaxed);
            }
            if changed {
                self.touch();
            }
        }
        let due: Vec<u32> = self.pending.iter().filter(|(_, t)| self.last_t - **t >= 0.05).map(|(k, _)| *k).collect();
        for id in due {
            self.pending.remove(&id);
            self.rebuild_one(id);
        }
        failures
    }

    pub fn enable(&mut self, id: u32) {
        let on = self.preset.blocks.iter().find(|b| b.id == id).is_some_and(|b| b.enabled);
        let failed = self.vst.get(&id).is_some_and(|p| p.failed.load(Relaxed)) || self.errs.contains_key(&id);
        if on && failed {
            if let Some(p) = self.vst.remove(&id) {
                self.retire(p);
            }
            self.rebuild_one(id);
        }
        self.engine.send(Cmd::Enable(id, on));
        self.touch();
    }

    pub fn insert_block(&mut self, kind: Kind) -> u32 {
        let id = self.preset.next_id();
        let at = match self.preset.blocks.last() {
            Some(BlockCfg {
                kind: Kind::Limiter { .. }, ..
            }) if !matches!(kind, Kind::Limiter { .. }) => self.preset.blocks.len() - 1,
            _ => self.preset.blocks.len(),
        };
        self.preset.blocks.insert(at, BlockCfg { id, enabled: true, kind });
        self.rebuild_all();
        id
    }

    pub fn save_due(&self) -> bool {
        self.dirty_preset.is_some_and(|t| self.last_t - t > 1.0)
    }

    pub fn activate(&mut self, preset: Preset) {
        self.retire_all();
        self.preset = preset;
        self.rebuild_all();
        self.dirty_preset = None;
    }

    pub fn export_eapo(&mut self, file: &std::path::Path) -> std::io::Result<()> {
        self.sync_vst_state();
        std::fs::write(file, micclean::fx::eapo::export(&self.preset.blocks, &self.base))
    }

    pub fn save_preset(&mut self) -> Result<(), String> {
        self.sync_vst_state();
        self.dirty_preset = None;
        self.store.save(&self.preset)
    }

    pub fn stats(&self) -> &micclean::stats::Stats {
        &self.engine.stats
    }

    fn builder_build(&mut self, b: &BlockCfg) -> (micclean::fx::chain::Fx, Option<String>) {
        let mut bld = Builder {
            vst: &mut self.vst,
            vol_db: self.shared.vol_db.get(),
            base: &self.base,
        };
        bld.build(b)
    }

    fn share_loud(&self) {
        let v = self
            .preset
            .blocks
            .iter()
            .filter_map(|b| match b.kind {
                Kind::Loudness {
                    ref_level,
                    ref_offset,
                    attenuation,
                } => Some((b.id, ref_level, ref_offset, attenuation)),
                _ => None,
            })
            .collect();
        *self.shared.loud.lock().unwrap() = v;
    }

    fn touch(&mut self) {
        if self.dirty_preset.is_none() {
            self.dirty_preset = Some(self.last_t);
        }
    }

    /// Recria a cadeia inteira (ordem, blocos novos ou removidos).
    pub fn rebuild_all(&mut self) {
        let ids: Vec<u32> = self.preset.blocks.iter().map(|b| b.id).collect();
        let gone: Vec<u32> = self.vst.keys().filter(|k| !ids.contains(k)).copied().collect();
        for k in gone {
            if let Some(p) = self.vst.remove(&k) {
                self.retire(p);
            }
        }
        let mut bld = Builder {
            vst: &mut self.vst,
            vol_db: self.shared.vol_db.get(),
            base: &self.base,
        };
        let (chain, errs) = build_chain(&self.preset, &mut bld);
        self.errs = errs.into_iter().collect();
        self.engine.send(Cmd::SetChain(chain));
        let aec = self.preset.blocks.iter().find_map(|b| {
            if let Kind::Aec { tuning } = &b.kind {
                Some(tuning.clone())
            } else {
                None
            }
        });
        let dfn = self.preset.blocks.iter().find_map(|b| {
            if let Kind::Denoise { atten_db, .. } = &b.kind {
                Some(*atten_db)
            } else {
                None
            }
        });
        if let Some(t) = aec {
            self.engine.send(Cmd::AecTuning(t));
        }
        if let Some(db) = dfn {
            self.engine.send(Cmd::Atten(db));
        }
        self.pending.clear();
        self.share_loud();
        self.touch();
    }

    fn rebuild_one(&mut self, id: u32) {
        let Some(b) = self.preset.blocks.iter().find(|b| b.id == id).cloned() else {
            return;
        };
        let (fx, e) = self.builder_build(&b);
        match e {
            Some(e) => {
                self.errs.insert(id, e);
            }
            None => {
                self.errs.remove(&id);
            }
        }
        self.engine.send(Cmd::Replace(id, Box::new(fx)));
    }

    pub fn live(&mut self, id: u32) {
        let Some(b) = self.preset.blocks.iter().find(|b| b.id == id) else {
            return;
        };
        let sr = SR as f64;
        let cmd = match &b.kind {
            Kind::Aec { tuning } => Cmd::AecTuning(tuning.clone()),
            Kind::Denoise { atten_db, .. } => Cmd::Atten(*atten_db),
            Kind::Preamp { gain_db } => Cmd::Gain(id, db(*gain_db)),
            Kind::Filter { p } => Cmd::Coefs(id, Coefs::new(p, sr)),
            Kind::Loudness {
                ref_level,
                ref_offset,
                attenuation,
            } => Cmd::Loud(id, loudness::coefs(*ref_level, *ref_offset, *attenuation, self.shared.vol_db.get(), sr)),
            Kind::Limiter { ceiling_db, release_ms } => Cmd::Lim(id, *ceiling_db, *release_ms),
            Kind::Compressor { p } => Cmd::Comp(id, *p),
            Kind::DeEsser { p } => Cmd::DeEss(id, *p),
            _ => return,
        };
        self.engine.send(cmd);
        if matches!(b.kind, Kind::Loudness { .. }) {
            self.share_loud();
        }
        self.touch();
    }

    pub fn sync_vst_state(&mut self) {
        for b in &mut self.preset.blocks {
            if let (Kind::Vst { chunk, params, .. }, Some(p)) = (&mut b.kind, self.vst.get(&b.id)) {
                let (c, ps) = p.get_state();
                *params = if c.is_some() { BTreeMap::new() } else { ps };
                *chunk = c;
            }
        }
    }

    fn retire(&mut self, p: Arc<VstPlugin>) {
        p.close_editor();
        self.retired.push((self.last_t, p));
    }

    pub fn replace_file(&mut self, id: u32, file: PathBuf) {
        let Some(block) = self.preset.blocks.iter_mut().find(|b| b.id == id) else {
            return;
        };
        match &mut block.kind {
            Kind::Convolution { file: path } => *path = file.to_string_lossy().into_owned(),
            Kind::Vst { library, chunk, params } => {
                *library = file.to_string_lossy().into_owned();
                *chunk = None;
                params.clear();
                if let Some(p) = self.vst.remove(&id) {
                    self.retire(p);
                }
            }
            _ => return,
        }
        self.rebuild_one(id);
        self.touch();
    }

    fn retire_all(&mut self) {
        for (_, p) in std::mem::take(&mut self.vst) {
            self.retire(p);
        }
    }

    pub fn close_all_editors(&self) {
        for p in self.vst.values() {
            p.close_editor();
        }
    }
}
