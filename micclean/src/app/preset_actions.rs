use super::*;

impl AmaApp {
    pub(super) fn save_preset(&mut self) {
        if let Err(e) = self.backend.save_preset() {
            self.note(tr!("não consegui salvar o preset: {e}", "could not save the preset: {e}"), true);
        }
    }

    pub(super) fn switch_preset(&mut self, name: &str) {
        self.auto_from = None;
        self.load_preset(name, true);
    }

    /// Programa em foco mudou: entra no preset dele ou volta ao escolhido à mão.
    pub(super) fn on_focus(&mut self, exe: &str) {
        static OWN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let own = OWN.get_or_init(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase()))
        });
        if !self.cfg.app.auto_preset || own.as_deref() == Some(exe) {
            return;
        }
        let rule = self
            .cfg
            .app
            .program_presets
            .iter()
            .find(|r| r.exe.trim().eq_ignore_ascii_case(exe) && self.names.contains(&r.preset))
            .map(|r| r.preset.clone());
        match rule {
            Some(p) => {
                if p != self.backend.preset.name {
                    let back = self.auto_from.clone().unwrap_or_else(|| self.backend.preset.name.clone());
                    log!("preset por programa: {exe} -> {p}");
                    if self.load_preset(&p, false) {
                        self.auto_from = Some(back);
                    }
                }
            }
            None => self.leave_auto(),
        }
    }

    pub(super) fn leave_auto(&mut self) {
        if let Some(m) = self.auto_from.take() {
            self.load_preset(&m, true);
        }
    }

    pub(super) fn load_preset(&mut self, name: &str, persist: bool) -> bool {
        if name == self.backend.preset.name {
            return true;
        }
        match self.backend.store.load(name) {
            Ok(p) => {
                self.save_preset();
                self.backend.activate(p);
                self.sel = None;
                self.open.clear();
                if persist {
                    self.cfg.app.preset = name.to_string();
                    self.dirty_cfg = true;
                }
                self.sync_tray();
                log!("preset: {name}");
                true
            }
            Err(e) => {
                self.note(e, true);
                false
            }
        }
    }

    pub(super) fn adopt_new(&mut self, p: Preset) {
        self.save_preset();
        self.backend.activate(p);
        self.sel = None;
        self.open.clear();
        self.save_preset();
        self.cfg.app.preset = self.backend.preset.name.clone();
        self.dirty_cfg = true;
        self.names = self.backend.store.list();
        self.sync_tray();
    }

    pub(super) fn import_eapo(&mut self) {
        let start = Path::new(r"C:\Program Files\EqualizerAPO\config");
        let Some(f) = rfd::FileDialog::new()
            .set_title(t!("Importar configuração do Equalizer APO", "Import Equalizer APO config"))
            .add_filter(t!("Texto", "Text"), &["txt"])
            .set_directory(start)
            .pick_file()
        else {
            return;
        };
        match eapo::import(&f) {
            Ok((blocks, warn)) => {
                let stem = f
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| t!("Importado", "Imported").into());
                let mut p = Preset::default_chain(&self.backend.store.unique(&stem));
                let lim = p.blocks.pop();
                let n = blocks.len();
                for mut b in blocks {
                    b.id = p.next_id();
                    p.blocks.push(b);
                }
                if let Some(mut l) = lim {
                    l.id = p.next_id();
                    p.blocks.push(l);
                }
                self.adopt_new(p);
                let mut lines = vec![tr!("{n} blocos importados de {}.", "{n} blocks imported from {}.", f.display())];
                lines.extend(warn);
                if !self.backend.errs.is_empty() {
                    lines.push(
                        t!(
                            "Alguns blocos não carregaram e estão marcados em vermelho.",
                            "Some blocks did not load and are marked in red."
                        )
                        .into(),
                    );
                }
                self.dialog = Some(Dialog::Info(t!("Importação concluída", "Import finished").into(), lines));
            }
            Err(e) => self.note(tr!("não consegui importar: {e}", "could not import: {e}"), true),
        }
    }

    pub(super) fn export_eapo(&mut self) {
        let Some(f) = rfd::FileDialog::new()
            .set_title(t!("Exportar para o Equalizer APO", "Export to Equalizer APO"))
            .add_filter(t!("Texto", "Text"), &["txt"])
            .set_file_name(format!("{}.txt", self.backend.preset.name))
            .save_file()
        else {
            return;
        };
        match self.backend.export_eapo(&f) {
            Ok(()) => self.note(tr!("exportado para {}", "exported to {}", f.display()), false),
            Err(e) => self.note(tr!("não consegui exportar: {e}", "could not export: {e}"), true),
        }
    }
}
