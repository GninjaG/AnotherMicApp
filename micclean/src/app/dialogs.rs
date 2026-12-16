use super::*;
pub(super) fn link(url: &str) {
    if url.starts_with("https://") {
        let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
    }
}

impl AmaApp {
    fn menu(&mut self, k: i32) {
        let mut items = vec![];
        match k {
            1 => {
                for name in &self.names {
                    items.push(("switch".to_owned(), name.clone()));
                }
            }
            2 => {
                for (key, label) in [
                    ("new", t!("Novo", "New")),
                    ("copy", t!("Duplicar", "Duplicate")),
                    ("rename", t!("Renomear", "Rename")),
                    ("delete", t!("Excluir", "Delete")),
                    ("import", t!("Importar do Equalizer APO", "Import from Equalizer APO")),
                    ("export", t!("Exportar para o Equalizer APO", "Export to Equalizer APO")),
                ] {
                    if key != "delete" || self.names.len() > 1 {
                        items.push((key.to_owned(), label.to_owned()));
                    }
                }
            }
            3 => {
                for i in 0..cards::NEW_COUNT {
                    if self
                        .backend
                        .preset
                        .blocks
                        .iter()
                        .any(|b| matches!((i, &b.kind), (7, Kind::Aec { .. }) | (8, Kind::Denoise { .. })))
                    {
                        continue;
                    }
                    items.push((format!("add:{i}"), cards::new_name(i).to_owned()));
                }
                items.push(("vst".into(), t!("Plugin VST  ›", "VST plugin  ›").into()));
            }
            4 => {
                let files = self.scan.get_or_insert_with(|| vst::scan(&self.cfg.app.vst_dirs));
                for (i, p) in files.iter().enumerate() {
                    items.push((format!("v:{i}"), cards::file_stem(&p.to_string_lossy())));
                }
                items.push(("browse".into(), t!("Procurar arquivo", "Browse for file").into()));
                items.push(("rescan".into(), t!("Atualizar lista", "Refresh list").into()));
            }
            _ => {}
        }
        let ui = self.window();
        ui.set_menu(model(items.iter().map(|(_, s)| s.as_str().into()).collect()));
        self.menu = items;
        ui.set_menu_kind(k);
    }
    fn choose(&mut self, idx: usize) {
        let Some((key, label)) = self.menu.get(idx).cloned() else { return };
        self.window().set_menu_kind(0);
        let current = self.backend.preset.name.clone();
        match key.as_str() {
            "switch" => self.switch_preset(&label),
            "new" => {
                self.dialog = Some(Dialog::Name(
                    NameKind::New,
                    self.backend.store.unique(t!("Novo preset", "New preset")),
                ))
            }
            "copy" => {
                self.dialog = Some(Dialog::Name(
                    NameKind::Duplicate,
                    self.backend.store.unique(&tr!("{current} cópia", "{current} copy")),
                ))
            }
            "rename" => self.dialog = Some(Dialog::Name(NameKind::Rename, current)),
            "delete" => {
                if let Some(next) = self.names.iter().find(|n| **n != current).cloned() {
                    if self.load_preset(&next, true) {
                        self.auto_from = None;
                        match self.backend.store.remove(&current) {
                            Ok(()) => self.note(
                                tr!("Preset {current} movido para _excluidos", "Preset {current} moved to _excluidos"),
                                false,
                            ),
                            Err(e) => self.note(e, true),
                        }
                        self.names = self.backend.store.list();
                        self.sync_tray();
                    }
                }
            }
            "import" => self.import_eapo(),
            "export" => self.export_eapo(),
            "vst" => self.menu(4),
            "rescan" => {
                self.scan = None;
                self.menu(4);
            }
            k if k.starts_with("add:") => {
                if let Ok(i) = k[4..].parse() {
                    self.insert_block(cards::new_kind(i));
                }
            }
            k => {
                let p = if k == "browse" {
                    self.pick_vst()
                } else {
                    k.strip_prefix("v:")
                        .and_then(|s| s.parse::<usize>().ok())
                        .and_then(|i| self.scan.as_ref()?.get(i).cloned())
                };
                if let Some(p) = p {
                    self.insert_block(Kind::Vst {
                        library: p.to_string_lossy().into_owned(),
                        params: Default::default(),
                        chunk: None,
                    });
                }
            }
        }
    }
    fn confirm(&mut self) {
        let Some(Dialog::Name(k, s)) = &self.dialog else { return };
        let name = s.trim().to_owned();
        if name.is_empty()
            || (self.names.iter().any(|n| n.eq_ignore_ascii_case(&name))
                && !matches!(k,NameKind::Rename if self.backend.preset.name.eq_ignore_ascii_case(&name)))
        {
            self.note(t!("Nome vazio ou já utilizado.", "Empty or duplicate name."), true);
            return;
        }
        let Some(Dialog::Name(k, _)) = self.dialog.take() else { return };
        match k {
            NameKind::New => self.adopt_new(Preset::default_chain(&name)),
            NameKind::Duplicate => {
                self.backend.sync_vst_state();
                let mut p = self.backend.preset.clone();
                p.name = name;
                self.adopt_new(p);
            }
            NameKind::Rename => {
                self.backend.sync_vst_state();
                let old = std::mem::replace(&mut self.backend.preset.name, name.clone());
                if let Err(e) = self.backend.store.rename(&old, &self.backend.preset) {
                    self.backend.preset.name = old;
                    self.note(e, true);
                } else {
                    for r in &mut self.cfg.app.program_presets {
                        if r.preset == old {
                            r.preset = name.clone();
                        }
                    }
                    if self.auto_from.as_deref() == Some(old.as_str()) {
                        self.auto_from = Some(name.clone());
                    }
                    self.cfg.app.preset = name;
                    self.dirty_cfg = true;
                    self.names = self.backend.store.list();
                    self.sync_tray();
                }
            }
        }
    }
    pub(super) fn close(&mut self) {
        if self.settings.capture.take().is_some() {
            self.apply_hotkeys();
        }
        match self.cfg.app.on_close.as_str() {
            "sair" => self.quit(),
            "bandeja" if self.sys.tray.is_some() => self.to_tray(),
            _ => {
                self.window().set_menu_kind(0);
                self.remember = false;
                self.dialog = Some(Dialog::Close);
                self.refresh_dialog();
            }
        }
    }
    pub(super) fn refresh_dialog(&mut self) {
        let ui = self.window();
        let capturing = self.settings.capture.is_some();
        ui.set_capturing(capturing);
        if capturing {
            ui.invoke_focus_keys();
        }
        if self.wizard.probe.is_none() {
            ui.set_progress(-1.);
        }
        let (title, fields) = match &self.dialog {
            None => {
                ui.set_modal(Default::default());
                return;
            }
            Some(Dialog::Info(name, lines)) => {
                let mut f: Vec<_> = lines.iter().map(|s| note(s.as_str())).collect();
                f.push(button("dismiss", "OK"));
                (name.as_str(), f)
            }
            Some(Dialog::Name(k, s)) => (
                match k {
                    NameKind::New => t!("Novo preset", "New preset"),
                    NameKind::Duplicate => t!("Duplicar", "Duplicate"),
                    NameKind::Rename => t!("Renomear preset", "Rename preset"),
                },
                vec![
                    input("name", t!("Nome", "Name"), s),
                    button("confirm", t!("Confirmar", "Confirm")),
                    button("dismiss", t!("Cancelar", "Cancel")),
                ],
            ),
            Some(Dialog::Close) => {
                let mut f = vec![
                    note(t!(
                        "Na bandeja o AMA continua tratando o microfone. Saindo, o Discord deixa de receber o som do CABLE.",
                        "In the tray AMA keeps processing the mic. If you quit, Discord stops getting sound from CABLE."
                    )),
                    toggle("remember", t!("Lembrar a escolha", "Remember my choice"), self.remember),
                ];
                if self.sys.tray.is_some() {
                    f.push(button("tray", t!("Ir para a bandeja", "Go to the tray")));
                }
                f.push(button("quit", t!("Sair do AMA", "Quit AMA")));
                f.push(button("dismiss", t!("Cancelar", "Cancel")));
                (t!("Fechar a janela", "Close the window"), f)
            }
            Some(Dialog::Settings) => (t!("Ajustes", "Settings"), self.settings_fields()),
            Some(Dialog::Wizard) => (t!("Primeiros passos", "Getting started"), self.wizard_fields()),
        };
        ui.set_modal(title.into());
        if self.form.row_count() != fields.len() {
            self.form.set_vec(fields);
        } else {
            for (i, f) in fields.into_iter().enumerate() {
                self.form.set_row_data(i, f);
            }
        }
    }

    pub(super) fn action(&mut self, key: &str, id: i32, v: f32, text: &str) {
        if self.stopped {
            return;
        }
        if id != -1 {
            self.edit(id as u32, key, v, text);
            return;
        }
        match key {
            "menu" => {
                self.menu(v as i32);
                return;
            }
            "choose" => self.choose(v as usize),
            "mute" => self.toggle(0),
            "bypass" => self.toggle(1),
            "monitor" => self.backend.set_monitor(!self.backend.stats().monitor.load(Relaxed)),
            "settings" => {
                self.settings.refresh();
                self.dialog = Some(Dialog::Settings);
            }
            "confirm" => {
                if !matches!(self.dialog, Some(Dialog::Name(..))) {
                    return;
                }
                self.confirm();
            }
            "name" => {
                if let Some(Dialog::Name(_, s)) = &mut self.dialog {
                    *s = text.into();
                }
                return;
            }
            "dismiss" => {
                if self.window().get_menu_kind() != 0 {
                    self.window().set_menu_kind(0);
                    return;
                }
                if matches!(self.dialog, Some(Dialog::Wizard)) {
                    self.finish_wizard();
                }
                if self.settings.capture.take().is_some() {
                    self.apply_hotkeys();
                }
                self.dialog = None;
            }
            "remember" => self.remember = v != 0.,
            "quit" | "tray" => {
                self.dialog = None;
                if self.remember {
                    self.cfg.app.on_close = if key == "tray" { "bandeja" } else { "sair" }.into();
                    self.save_cfg();
                }
                if key == "quit" {
                    self.quit();
                    return;
                } else {
                    self.to_tray();
                }
            }
            "later" => self.upd = Upd::None,
            "release" => {
                if let Upd::Available(r) = &self.upd {
                    link(&r.page);
                }
            }
            "update" => {
                if let Upd::Available(r) = std::mem::replace(&mut self.upd, Upd::None) {
                    self.start_update(r);
                }
            }
            k if k.starts_with("wiz-") => self.wizard_action(k, v, text),
            _ => {
                self.setting(key, v, text);
                if key.starts_with("exe:") {
                    return;
                }
            }
        }
        self.refresh();
    }
}
