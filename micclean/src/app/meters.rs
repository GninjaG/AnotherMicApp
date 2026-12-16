use super::*;

impl AmaApp {
    /// Leitura suavizada do medidor por bloco (sem alocar).
    pub(super) fn update_block_meters(&mut self) {
        let st = self.backend.stats();
        if st.bypass.load(Relaxed) || st.mute.load(Relaxed) {
            self.meters.clear();
            self.meter_times.clear();
            return;
        }
        let now = self.backend.last_t;
        let mut seen = [0u32; micclean::stats::MAX_BLOCKS];
        let mut n_seen = 0usize;
        let meters = &mut self.meters;
        let meter_times = &mut self.meter_times;
        micclean::stats::read_block_meters(st, |id, v| {
            if n_seen < seen.len() {
                seen[n_seen] = id;
                n_seen += 1;
            }
            if v.is_finite() {
                let prev = meters.get(&id).copied().filter(|p| p.is_finite());
                let smoothed = match prev {
                    Some(p) => p + 0.2 * (v - p),
                    None => v,
                };
                meters.insert(id, smoothed);
                meter_times.insert(id, now);
            } else if meter_times.get(&id).is_some_and(|&t| now - t > 2.0) {
                meters.remove(&id);
                meter_times.remove(&id);
            }
        });
        let seen = &seen[..n_seen];
        meters.retain(|id, _| seen.contains(id));
        meter_times.retain(|id, _| seen.contains(id));
    }
}

impl AmaApp {
    pub(super) fn display_levels(&mut self, ui: &AmaWindow, now: f64, dt: f32) {
        let st = self.backend.stats();
        let (pi, po) = (take_peak(&st.in_peak), take_peak(&st.out_peak));
        if self.cfg.app.show_meters {
            self.m_in.feed(pi, now, dt);
            self.m_out.feed(po, now, dt);
            let m = ui.global::<Monitor>();
            m.set_input(self.m_in.reading(m.get_input()));
            m.set_output(self.m_out.reading(m.get_output()));
        }
        for (i, b) in self.backend.preset.blocks.iter().enumerate() {
            let d = self.meters.get(&b.id).copied().filter(|d| b.enabled && d.is_finite());
            let prev = self.levels.row_data(i).unwrap_or_default();
            if let Some(d) = d {
                if prev.text.is_empty() || (prev.value * 10.).round() != (d * 10.).round() {
                    self.levels.set_row_data(
                        i,
                        Reading {
                            value: d,
                            text: if d < -60. {
                                "< -60 dB".into()
                            } else {
                                format!("{d:+.1} dB").into()
                            },
                        },
                    );
                }
            } else if !prev.text.is_empty() {
                self.levels.set_row_data(i, Reading::default());
            }
        }
    }
    pub(super) fn status(&self, ui: &AmaWindow) {
        if !self.cfg.app.show_status {
            return;
        }
        let st = self.backend.stats();
        let d = &self.cfg.devices;
        let line = |label: &str, name: &str, ok: bool, idle: bool, key: &str, reading: String| Device {
            label: label.into(),
            device: if name.is_empty() {
                t!("padrão do Windows", "Windows default").into()
            } else {
                name.into()
            },
            status: if idle {
                0
            } else if ok {
                1
            } else {
                -1
            },
            key: key.into(),
            reading: reading.into(),
        };
        let ms = st.proc_ms_avg.get();
        let ad = st.aec_delay_ms.get();
        let data = vec![
            line(
                t!("Microfone", "Microphone"),
                &d.mic,
                st.mic_ok.load(Relaxed),
                false,
                t!("Processamento", "Processing"),
                tr!("{ms:.2} ms de 10 ms", "{ms:.2} ms of 10 ms"),
            ),
            line(
                t!("Saída", "Output"),
                &d.output,
                st.out_ok.load(Relaxed),
                false,
                t!("Carga do motor", "Engine load"),
                format!("{:.0}%", st.cpu_pct.get()),
            ),
            line(
                t!("Referência", "Reference"),
                &d.speakers,
                st.ref_ok.load(Relaxed),
                !st.aec_active.load(Relaxed),
                t!("Atraso do eco", "Echo delay"),
                if ad.is_finite() { format!("{ad:.0} ms") } else { "-".into() },
            ),
            line(
                t!("Escuta", "Monitor"),
                &d.monitor,
                st.mon_ok.load(Relaxed),
                !st.monitor.load(Relaxed),
                t!("Falhas de buffer", "Buffer underruns"),
                (get(&st.out_underruns) + get(&st.ref_underruns)).to_string(),
            ),
        ];
        let m = ui.global::<Monitor>();
        if !m.get_devices().iter().eq(data.iter().cloned()) {
            m.set_devices(model(data));
        }
    }
}
