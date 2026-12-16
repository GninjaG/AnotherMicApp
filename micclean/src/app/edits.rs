use super::*;

impl AmaApp {
    pub(super) fn insert_block(&mut self, kind: Kind) {
        let id = self.backend.insert_block(kind);
        self.open.insert(id);
        self.sel = Some(id);
    }

    pub(super) fn pick_vst(&self) -> Option<PathBuf> {
        let own = micclean::config::data_dir().join("VST");
        let has = std::fs::read_dir(&own).is_ok_and(|mut r| r.next().is_some());
        let dir = if has {
            own
        } else {
            self.cfg
                .app
                .vst_dirs
                .iter()
                .find(|d| Path::new(d).is_dir())
                .map(PathBuf::from)
                .unwrap_or(own)
        };
        rfd::FileDialog::new()
            .set_title(t!("Plugin VST2 (64 bits)", "VST2 plugin (64-bit)"))
            .add_filter(t!("Plugin VST", "VST plugin"), &["dll"])
            .set_directory(dir)
            .pick_file()
    }
}

impl AmaApp {
    pub(super) fn refresh(&mut self) {
        if self.hidden || self.ui.is_none() {
            return;
        }
        let ui = self.window();
        let a = &self.cfg.app;
        let m = ui.global::<Monitor>();
        ui.global::<Theme>().set_en(i18n::en());
        ui.global::<Theme>().set_motion(a.animations);
        m.set_meters(a.show_meters);
        m.set_status(a.show_status);
        m.set_curve(a.show_curve);
        m.set_spectrum(a.show_spectrum);
        if !a.show_spectrum {
            self.spec = None;
            self.spec_tmp = Vec::new();
            m.set_signal(Default::default());
        }
        let st = self.backend.stats();
        m.set_bypass(st.bypass.load(Relaxed));
        ui.set_mute(st.mute.load(Relaxed));
        ui.set_monitor_on(st.monitor.load(Relaxed));
        ui.set_preset(self.backend.preset.name.as_str().into());
        let count = self.backend.preset.blocks.len();
        while self.blocks.row_count() > count {
            self.blocks.remove(count);
            self.levels.remove(count);
        }
        for i in 0..count {
            self.refresh_card(i);
        }
        self.graph.invalidate();
        self.status(&ui);
        self.refresh_dialog();
    }

    fn refresh_card(&mut self, i: usize) {
        let vol = self.backend.volume_db();
        let b = &mut self.backend.preset.blocks[i];
        let id = b.id;
        let expanded = self.open.contains(&id);
        let sub = cards::subtitle(b, &self.backend.vst);
        let (title, sub) = if matches!(b.kind, Kind::Vst { .. }) {
            (sub, cards::title(&b.kind).to_owned())
        } else {
            (cards::title(&b.kind).to_owned(), sub)
        };
        let fields = if expanded {
            cards::controls(&mut b.kind, self.backend.vst.get(&id), vol, "", 0., "")
        } else {
            vec![]
        };
        let mut block = Block {
            id: id as i32,
            title: title.into(),
            sub: sub.into(),
            enabled: b.enabled,
            expanded,
            selected: Some(id) == self.sel,
            error: self.backend.errs.get(&id).map(|s| s.as_str().into()).unwrap_or_default(),
            fields: model(fields),
        };
        if let Some(old) = self.blocks.row_data(i) {
            // Mantém o conteúdo durante o recolhimento, sem reconstruir os controles.
            if old.id == block.id && !expanded && old.expanded && self.cfg.app.animations {
                block.fields = old.fields.clone();
                slint::Timer::single_shot(Duration::from_millis(170), move || {
                    dispatch(|a| {
                        if a.blocks.row_data(i).is_some_and(|row| row.id == id as i32 && !row.expanded) {
                            a.refresh_card(i);
                        }
                    })
                });
            } else if old.id == block.id && old.fields.row_count() == block.fields.row_count() {
                for (j, f) in block.fields.iter().enumerate() {
                    old.fields.set_row_data(j, f);
                }
                block.fields = old.fields;
            }
            self.blocks.set_row_data(i, block);
        } else {
            self.levels.push(Reading::default());
            self.blocks.push(block);
        }
    }

    pub(super) fn point(&mut self, event: &str, x: f32, y: f32, w: f32, h: f32) {
        let edit = self.graph.edit(event, x, y, w, h, &mut self.backend.preset.blocks, &mut self.sel);
        if event == "down" && self.graph.drag.is_some() {
            if let Some(id) = self.sel {
                self.open.insert(id);
            }
            self.refresh();
        }
        if let Some((id, rebuild)) = edit {
            if rebuild {
                self.backend.schedule_rebuild(id)
            } else {
                self.backend.live(id)
            }
            if let Some(i) = self.backend.preset.blocks.iter().position(|b| b.id == id) {
                self.refresh_card(i);
            }
            self.graph.invalidate();
        }
    }

    pub(super) fn edit(&mut self, id: u32, key: &str, v: f32, s: &str) {
        let Some(i) = self.backend.preset.blocks.iter().position(|b| b.id == id) else {
            return;
        };
        match key {
            "expand" => {
                if !self.open.remove(&id) {
                    self.open.insert(id);
                }
                self.sel = Some(id);
            }
            "enable" => {
                let b = &mut self.backend.preset.blocks[i];
                b.enabled = !b.enabled;
                self.backend.enable(id);
            }
            "remove" => {
                if self.armed.is_some_and(|(k, t)| k == id && self.backend.last_t - t < 2.) {
                    self.backend.preset.blocks.remove(i);
                    self.backend.rebuild_all();
                    self.open.remove(&id);
                    if self.sel == Some(id) {
                        self.sel = None;
                    }
                    self.armed = None;
                    self.window().set_armed(-1);
                } else {
                    self.armed = Some((id, self.backend.last_t));
                    self.window().set_armed(id as i32);
                }
            }
            "move" => {
                let blocks = &mut self.backend.preset.blocks;
                let j = (v as usize).min(blocks.len() - 1);
                if i != j {
                    let b = blocks.remove(i);
                    blocks.insert(j, b);
                    self.backend.rebuild_all();
                }
            }
            "editor" => {
                if let Some(p) = self.backend.vst.get(&id).cloned() {
                    if p.editor_open() {
                        p.close_editor()
                    } else if let Err(e) = p.open_editor() {
                        self.note(format!("{}: {e}", p.name), true);
                    }
                }
            }
            "ir" | "vst-file" => {
                let path = if key == "ir" {
                    rfd::FileDialog::new()
                        .set_title(t!("Resposta ao impulso", "Impulse response"))
                        .add_filter("WAV", &["wav"])
                        .pick_file()
                } else {
                    self.pick_vst()
                };
                if let Some(f) = path {
                    self.backend.replace_file(id, f);
                }
            }
            _ => {
                let vol = self.backend.volume_db();
                let kind = &mut self.backend.preset.blocks[i].kind;
                cards::controls(kind, self.backend.vst.get(&id), vol, key, v, s);
                if matches!(kind, Kind::GraphicEq { .. } | Kind::Delay { .. }) {
                    self.backend.schedule_rebuild(id)
                } else {
                    self.backend.live(id)
                }
                self.refresh_card(i);
                self.graph.invalidate();
                return;
            }
        }
        self.refresh();
    }
}
