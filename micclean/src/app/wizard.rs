use super::*;
use micclean::audio::{self, DevInfo};
use wasapi::Direction;
#[derive(Default)]
pub struct Wizard {
    step: u8,
    cable: Option<String>,
    mics: Vec<DevInfo>,
    mic: String,
    pub probe: Option<(f64, Vec<f32>)>,
    noise_db: Option<f32>,
    atten: f64,
}

const MEASURE_S: f64 = 3.0;

/// Ambiente mais silencioso pede menos redução, que soa mais natural.
pub fn suggest_atten(noise_db: f32) -> f32 {
    match noise_db {
        n if n < -70.0 => 12.0,
        n if n < -60.0 => 18.0,
        n if n < -50.0 => 24.0,
        n if n < -40.0 => 36.0,
        _ => 100.0,
    }
}

impl Wizard {
    pub(super) fn scan(&mut self, current_mic: &str) {
        self.cable = audio::list(Direction::Render)
            .unwrap_or_default()
            .into_iter()
            .find(|d| audio::is_cable_input(&d.name))
            .map(|d| d.name);
        self.mics = audio::list(Direction::Capture)
            .unwrap_or_default()
            .into_iter()
            .filter(|d| !d.name.to_lowercase().contains("cable output"))
            .collect();
        if !self.mics.iter().any(|d| d.name == self.mic) {
            let m = current_mic.to_lowercase();
            let cur = self.mics.iter().find(|d| !m.is_empty() && d.name.to_lowercase().contains(&m));
            self.mic = cur
                .or_else(|| self.mics.iter().find(|d| d.is_default))
                .or(self.mics.first())
                .map(|d| d.name.clone())
                .unwrap_or_default();
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn sugestao_cresce_com_o_ruido() {
        let v: Vec<f32> = [-80.0, -65.0, -55.0, -45.0, -30.0]
            .iter()
            .map(|&n| super::suggest_atten(n))
            .collect();
        assert!(v.windows(2).all(|w| w[0] < w[1]));
    }
}

impl AmaApp {
    pub(super) fn start_wizard(&mut self) {
        if self.settings.capture.take().is_some() {
            self.apply_hotkeys();
        }
        self.settings.refresh();
        self.wizard = Wizard::default();
        self.wizard.scan(&self.cfg.devices.mic);
        self.dialog = Some(Dialog::Wizard);
    }
    pub(super) fn finish_wizard(&mut self) {
        self.cfg.app.setup_pending = false;
        self.dirty_cfg = true;
        self.dialog = None;
        self.wizard.probe = None;
    }
    pub(super) fn wizard_fields(&self) -> Vec<Field> {
        let w = &self.wizard;
        let mut f = vec![];
        match w.step {
            0 => {
                f.push(section(t!("Cabo virtual", "Virtual cable")));
                if let Some(n) = &w.cable {
                    f.push(note(tr!("Encontrado: {n}", "Found: {n}")));
                    f.push(note(t!(
                        "O AMA manda a voz tratada para ele, e o Discord lê do outro lado.",
                        "AMA sends processed voice into it and Discord reads it on the other end."
                    )));
                    self.settings.cable_fields(&mut f);
                    f.push(button("wiz-next", t!("Próximo", "Next")));
                } else {
                    f.push(note(t!(
                        "VB-Cable não encontrado. Instale o driver e reinicie se solicitado.",
                        "VB-Cable not found. Install the driver and restart if prompted."
                    )));
                    f.push(button("wiz-url", "vb-audio.com/Cable"));
                    f.push(button("wiz-retry", t!("Verificar de novo", "Check again")));
                    f.push(button("wiz-next", t!("Pular", "Skip")));
                }
            }
            1 => {
                f.push(section(t!("Escolha o mic que você usa para falar.", "Pick the mic you talk into.")));
                let idx = w.mics.iter().position(|d| d.name == w.mic).unwrap_or(0);
                f.push(choice(
                    "wiz-mic",
                    t!("Microfone", "Microphone"),
                    w.mics.iter().map(|d| d.name.clone()),
                    idx,
                ));
                if !w.mic.is_empty() {
                    f.push(button("wiz-next", t!("Próximo", "Next")));
                }
                f.push(button("wiz-back", t!("Voltar", "Back")));
            }
            2 => {
                f.push(section(t!("Ruído do ambiente", "Room noise")));
                f.push(note(t!(
                    "Fique em silêncio e clique em Medir. Leva 3 segundos.",
                    "Stay quiet and click Measure. It takes 3 seconds."
                )));
                if w.probe.is_none() {
                    if let Some(n) = w.noise_db {
                        let suggested = suggest_atten(n);
                        f.push(note(tr!(
                            "Ruído medido: {n:.0} dBFS. Sugestão: {suggested:.0} dB.",
                            "Measured noise: {n:.0} dBFS. Suggested: {suggested:.0} dB."
                        )));
                        f.push(slider(
                            "wiz-atten",
                            t!("Atenuação máxima", "Max reduction"),
                            w.atten,
                            (6., 100.),
                            " dB",
                            false,
                            0,
                        ));
                        f.push(button("wiz-apply", t!("Aplicar", "Apply")));
                    }
                    if !self.backend.stats().mic_ok.load(Relaxed) {
                        f.push(note(t!("Microfone ainda não conectado.", "Microphone not connected yet.")));
                    }
                    f.push(button(
                        "wiz-measure",
                        if w.noise_db.is_some() {
                            t!("Medir de novo", "Measure again")
                        } else {
                            t!("Medir", "Measure")
                        },
                    ));
                    f.push(button("wiz-next", t!("Pular", "Skip")));
                    f.push(button("wiz-back", t!("Voltar", "Back")));
                }
            }
            _ => {
                f.push(section(t!("Tudo pronto", "All set")));
                f.push(note(t!(
                    "No Discord, jogos e outros programas, escolha CABLE Output como microfone.",
                    "In Discord, games and other apps choose CABLE Output as your microphone."
                )));
                f.push(button("dismiss", t!("Concluir", "Finish")));
            }
        }
        f
    }
    pub(super) fn poll_wizard(&mut self, now: f64) {
        if !matches!(self.dialog, Some(Dialog::Wizard)) {
            return;
        }
        let ui = self.window();
        if let Some((start, samples)) = &mut self.wizard.probe {
            let st = self.backend.stats();
            let ms = st.in_ms.get();
            if st.mic_ok.load(Relaxed) && ms.is_finite() {
                samples.push((10. * (ms + 1e-12).log10()) as f32);
            }
            let p = (now - *start) / MEASURE_S;
            ui.set_progress(p.min(1.) as f32);
            if p >= 1. {
                samples.sort_by(f32::total_cmp);
                let n = samples.get(samples.len() / 2).copied();
                self.wizard.noise_db = n;
                self.wizard.atten = n.map(suggest_atten).unwrap_or(100.) as f64;
                self.wizard.probe = None;
                self.refresh_dialog();
            }
        }
    }
    pub(super) fn wizard_action(&mut self, key: &str, v: f32, s: &str) {
        let w = &mut self.wizard;
        match key {
            "wiz-url" => dialogs::link("https://vb-audio.com/Cable/"),
            "wiz-retry" => self.start_wizard(),
            "wiz-mic" => w.mic = s.into(),
            "wiz-back" => w.step = w.step.saturating_sub(1),
            "wiz-next" => {
                if w.step == 1 {
                    self.cfg.devices.mic = w.mic.clone();
                    if let Some(out) = &w.cable {
                        self.cfg.devices.output = out.clone();
                    }
                    self.backend.set_devices(self.cfg.devices.clone());
                    self.dirty_cfg = true;
                }
                w.step += 1;
            }
            "wiz-measure" => w.probe = Some((self.backend.last_t, Vec::new())),
            "wiz-atten" => w.atten = rounded(v, 6., 100., 0),
            "wiz-apply" => {
                w.step = 3;
                if let Some(id) = self.backend.preset.blocks.iter_mut().find_map(|b| {
                    if let Kind::Denoise { atten_db, .. } = &mut b.kind {
                        *atten_db = w.atten as f32;
                        Some(b.id)
                    } else {
                        None
                    }
                }) {
                    self.backend.live(id);
                } else {
                    self.note(
                        t!("O preset não tem redução de ruído.", "This preset has no noise reduction block."),
                        true,
                    );
                }
            }
            _ => {}
        }
    }
}
