use super::*;
use micclean::audio;
use wasapi::Direction;
#[derive(Default)]
pub(super) struct Settings {
    pub hotkey_err: Option<String>,
    pub capture: Option<usize>,
    caps: Vec<String>,
    renders: Vec<String>,
    programs: Vec<String>,
    seen: u64,
    cable: Option<(u32, u32)>,
    pick: u32,
    reboot: bool,
    busy: Option<std::sync::mpsc::Receiver<Result<i32, String>>>,
}
impl Settings {
    pub fn refresh(&mut self) {
        self.seen = audio::hotplug();
        let list = |d| audio::list(d).unwrap_or_default().into_iter().map(|v| v.name).collect();
        self.caps = list(Direction::Capture);
        self.renders = list(Direction::Render);
        self.programs = sys::window_programs();
        self.cable = cable::read();
        self.pick = self.cable.map(|v| v.0.min(1024)).unwrap_or(1024);
    }
    pub fn cable_fields(&self, rows: &mut Vec<Field>) {
        let Some((now, sr)) = self.cable else {
            rows.push(note(t!("VB-Cable não instalado", "VB-Cable not installed")));
            return;
        };
        let format = |v: u32| format!("{v} ({:.0} ms)", v as f64 * 1000. / sr.max(1) as f64);
        rows.push(choice(
            "cable",
            t!("Buffer do VB-Cable", "VB-Cable buffer"),
            cable::CHOICES.map(format),
            cable::CHOICES.iter().position(|n| *n == self.pick).unwrap_or(1),
        ));
        rows.push(note(tr!(
            "Agora {}. Aplicar exige permissão de administrador. O valor anterior fica em backups.",
            "Now {}. Applying requires administrator permission. The previous value is backed up.",
            format(now)
        )));
        if self.busy.is_some() {
            rows.push(note(t!("Aplicando…", "Applying…")));
            return;
        }
        rows.push(button("apply-cable", t!("Aplicar buffer", "Apply buffer")));
        if self.reboot {
            rows.push(note(t!(
                "Reinicie o PC ou force agora. Isso interrompe todo o áudio do Windows por alguns segundos.",
                "Restart the PC or force now. This interrupts all Windows audio for several seconds."
            )));
            rows.push(button("force", t!("Forçar agora", "Force it now")));
        }
    }
}
impl AmaApp {
    pub(super) fn poll_settings(&mut self) {
        if let Some(r) = self.settings.busy.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(r) => Some(r),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(t!("Processo encerrado", "Process exited").into())),
            _ => None,
        }) {
            self.settings.busy = None;
            self.settings.cable = cable::read();
            self.settings.reboot = r == Ok(2);
            match r {
                Ok(0) => self.note(t!("Buffer aplicado.", "Buffer applied."), false),
                Ok(2) => self.note(t!("Gravado. Reinicie o PC.", "Saved. Restart the PC."), false),
                Ok(_) => self.note(t!("Não foi possível aplicar.", "Could not apply."), true),
                Err(e) => self.note(e, true),
            }
            self.refresh_dialog();
        }
        if matches!(self.dialog, Some(Dialog::Settings | Dialog::Wizard)) && self.settings.seen != audio::hotplug() {
            self.settings.refresh();
            if matches!(self.dialog, Some(Dialog::Wizard)) {
                self.wizard.scan(&self.cfg.devices.mic);
            }
            self.refresh_dialog();
        }
    }
    pub(super) fn settings_fields(&self) -> Vec<Field> {
        let a = &self.cfg.app;
        let d = &self.cfg.devices;
        let s = &self.settings;
        let mut f = vec![section(t!("Dispositivos", "Devices"))];
        for (key, label, list, cur) in [
            ("mic", t!("Microfone", "Microphone"), &s.caps, &d.mic),
            ("out", t!("Saída (para os programas)", "Output (for apps)"), &s.renders, &d.output),
            ("ref", t!("Referência do eco", "Echo reference"), &s.renders, &d.speakers),
            ("mon", t!("Escuta", "Monitor"), &s.renders, &d.monitor),
        ] {
            let mut opts = list.clone();
            if key != "out" {
                opts.insert(0, t!("Padrão do Windows", "Windows default").into());
            }
            let idx = if cur.is_empty() && key != "out" {
                0
            } else {
                opts.iter()
                    .position(|v| !cur.is_empty() && audio::name_matches(v, cur))
                    .unwrap_or_else(|| {
                        opts.push(tr!("{cur} (não encontrado)", "{cur} (not found)"));
                        opts.len() - 1
                    })
            };
            f.push(choice(key, label, opts, idx));
        }
        f.push(note(t!(
            "Escolha CABLE Input na saída. No Discord ou jogo, use CABLE Output como microfone.",
            "Select CABLE Input as output. In Discord or games use CABLE Output as the microphone."
        )));
        f.push(slider(
            "volume",
            t!("Volume da escuta", "Monitor volume"),
            a.monitor_gain_db,
            (-40., 12.),
            " dB",
            false,
            1,
        ));
        f.push(toggle(
            "raw",
            t!("Ignorar efeitos do Windows (RAW)", "Skip Windows effects (RAW)"),
            d.mic_raw,
        ));
        f.push(section(t!("Latência", "Latency")));
        f.push(toggle("low", t!("Modo rápido", "Fast mode"), a.low_latency));
        f.push(note(t!(
            "DeepFilterNet sem antecipação usa mais CPU e reduz um pouco menos o ruído.",
            "DeepFilterNet without lookahead uses more CPU and removes slightly less noise."
        )));
        f.push(toggle("exclusive", t!("Saída exclusiva", "Exclusive output"), d.out_exclusive));
        f.push(note(t!(
            "Experimental. Impede outros programas de usar a mesma saída.",
            "Experimental. Other programs cannot use this output."
        )));
        s.cable_fields(&mut f);
        f.push(section(t!("Atalhos globais", "Global hotkeys")));
        for (i, k, label) in [(0, &a.hotkey_mute, t!("Mutar", "Mute")), (1, &a.hotkey_bypass, "Bypass")] {
            let current = if s.capture == Some(i) {
                t!("Pressione o atalho (Esc cancela)", "Press the hotkey (Esc cancels)")
            } else if k.is_empty() {
                t!("Nenhum", "None")
            } else {
                k
            };
            f.push(button(&format!("capture:{i}"), format!("{label}    {current}")));
            if !k.is_empty() {
                f.push(button(&format!("clear:{i}"), t!("Limpar", "Clear")));
            }
        }
        if let Some(e) = &s.hotkey_err {
            f.push(note(e.as_str()));
        }
        f.push(section(t!("Sistema", "System")));
        f.push(toggle(
            "startup",
            t!("Abrir na bandeja ao ligar o PC", "Start in tray at login"),
            a.autostart,
        ));
        f.push(choice(
            "close",
            t!("Ao fechar a janela", "When closing the window"),
            [
                t!("Perguntar", "Ask"),
                t!("Ir para a bandeja", "Go to the tray"),
                t!("Sair do AMA", "Quit AMA"),
            ],
            match a.on_close.as_str() {
                "bandeja" => 1,
                "sair" => 2,
                _ => 0,
            },
        ));
        f.push(choice(
            "lang",
            t!("Idioma", "Language"),
            ["Português", "English"],
            i18n::en() as usize,
        ));
        f.push(toggle("updates", t!("Procurar atualizações", "Check for updates"), a.check_updates));
        f.push(section(t!("Presets por programa", "Per-program presets")));
        f.push(toggle("auto", t!("Troca automática", "Auto switch"), a.auto_preset));
        f.push(note(t!(
            "Ao sair do programa, volta para o preset que você escolheu.",
            "When you leave the program, AMA restores your preset."
        )));
        for (j, r) in a.program_presets.iter().enumerate() {
            f.push(input(&format!("exe:{j}"), t!("Programa", "Program"), &r.exe));
            let idx = self.names.iter().position(|n| n == &r.preset);
            f.push(choice(&format!("rule:{j}"), "Preset", self.names.iter().cloned(), idx.unwrap_or(0)));
            if idx.is_none() {
                f.push(note(t!("Preset não existe", "Preset missing")));
            }
            f.push(button(&format!("delrule:{j}"), t!("Remover", "Remove")));
        }
        let mut names = vec![t!("Adicionar programa aberto", "Add an open program").to_owned()];
        names.extend(s.programs.clone());
        f.push(choice("program", t!("Programa", "Program"), names, 0));
        f.push(button("program-file", t!("Adicionar por nome", "Add by name")));
        f.push(section(t!("Aparência", "Appearance")));
        for (key, label, val) in [
            ("curve", t!("Curva do EQ", "EQ curve"), a.show_curve),
            ("spectrum", t!("Espectro", "Spectrum"), a.show_spectrum),
            ("meters", t!("Medidores", "Meters"), a.show_meters),
            ("status", t!("Status do motor", "Engine status"), a.show_status),
            ("animations", t!("Animações", "Animations"), a.animations),
        ] {
            f.push(toggle(key, label, val));
        }
        f.push(section(t!("Pasta do AMA", "AMA folder")));
        f.push(note(micclean::config::data_dir().display().to_string()));
        f.push(button("folder", t!("Abrir pasta", "Open folder")));
        f.push(button("folder-vst", t!("Abrir pasta VST", "Open VST folder")));
        f.push(section(t!("Pastas de plugins VST", "VST plugin folders")));
        for (i, path) in a.vst_dirs.iter().enumerate() {
            f.push(note(format!("{} {path}", if Path::new(path).is_dir() { "●" } else { "⚠" })));
            f.push(button(&format!("dir:{i}"), t!("Remover", "Remove")));
        }
        f.push(button("add-dir", t!("Adicionar pasta", "Add folder")));
        f.push(button("assistant", t!("Abrir assistente", "Getting started")));
        f.push(section(t!("Sobre", "About")));
        f.push(note(format!(
            "AMA {} · @ruptvra ♥   ·   Rust + Slint   ·   WebRTC AEC3   ·   DeepFilterNet 3",
            env!("CARGO_PKG_VERSION")
        )));
        f.push(note(t!(
            "Filtros e efeitos portados do Equalizer APO (GPL-2.0).",
            "Filters and effects ported from Equalizer APO (GPL-2.0)."
        )));
        f.push(button("coffee", "Buy me a coffee"));
        f.push(row("about", "", ""));
        f
    }
    pub(super) fn hotkey(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool) {
        let Some(i) = self.settings.capture else { return };
        use slint::platform::Key;
        if key != SharedString::from(Key::Escape).as_str() {
            let mut name = key.to_uppercase();
            for k in [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
                Key::Insert,
                Key::Home,
                Key::End,
                Key::PageUp,
                Key::PageDown,
                Key::Pause,
            ] {
                if key == SharedString::from(k).as_str() {
                    name = format!("{k:?}");
                    break;
                }
            }
            if !(ctrl || alt || shift || name.starts_with('F') && name.len() > 1) {
                return;
            }
            let combo = format!(
                "{}{}{}{name}",
                if ctrl { "Ctrl+" } else { "" },
                if alt { "Alt+" } else { "" },
                if shift { "Shift+" } else { "" }
            );
            if sys::parse_hotkey(&combo).is_none() {
                return;
            }
            if i == 0 {
                self.cfg.app.hotkey_mute = combo;
            } else {
                self.cfg.app.hotkey_bypass = combo;
            }
            self.apply_hotkeys();
            self.dirty_cfg = true;
        }
        self.settings.capture = None;
        self.refresh_dialog();
    }
    pub(super) fn setting(&mut self, k: &str, v: f32, text: &str) {
        let a = &mut self.cfg.app;
        let d = &mut self.cfg.devices;
        let s = &mut self.settings;
        let on = v != 0.;
        let i = v as usize;
        self.dirty_cfg = true;
        match k {
            "mic" | "out" | "ref" | "mon" | "raw" | "exclusive" => {
                let name = if i == 0 && k != "out" {
                    String::new()
                } else {
                    let list = if k == "mic" { &s.caps } else { &s.renders };
                    let Some(name) = list.get(i.saturating_sub((k != "out") as usize)) else {
                        return;
                    };
                    name.clone()
                };
                match k {
                    "mic" => d.mic = name,
                    "out" if !name.is_empty() => d.output = name,
                    "ref" => d.speakers = name,
                    "mon" => d.monitor = name,
                    "raw" => d.mic_raw = on,
                    "exclusive" => d.out_exclusive = on,
                    _ => return,
                }
                self.backend.set_devices(d.clone());
            }
            "volume" => {
                a.monitor_gain_db = rounded(v, -40., 12., 1);
                self.backend.set_monitor_gain(a.monitor_gain_db);
            }
            "low" => {
                a.low_latency = on;
                self.backend.set_low_latency(on);
            }
            "cable" => {
                if let Some(n) = cable::CHOICES.get(i) {
                    s.pick = *n;
                }
            }
            "apply-cable" | "force" if s.busy.is_none() => {
                let arg = if k == "force" { "force".into() } else { s.pick.to_string() };
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(cable::apply(arg));
                    wake();
                });
                s.busy = Some(rx);
                s.reboot = false;
            }
            "startup" => {
                a.autostart = on;
                sys::set_autostart(on);
            }
            "close" => a.on_close = ["perguntar", "bandeja", "sair"][i.min(2)].into(),
            "lang" => {
                a.language = if on { "en" } else { "pt" }.into();
                i18n::set(&a.language);
                self.sys.set_language();
                self.apply_hotkeys();
            }
            "auto" => {
                a.auto_preset = on;
                self.sys.set_focus_watch(on);
                if !on {
                    self.leave_auto();
                }
            }
            "program" | "program-file" => {
                let exe = if k == "program" {
                    if i == 0 {
                        return;
                    }
                    text.to_owned()
                } else {
                    String::new()
                };
                a.program_presets.push(micclean::config::ProgramPreset {
                    exe,
                    preset: self.backend.preset.name.clone(),
                });
            }
            "updates" => a.check_updates = on,
            "curve" => a.show_curve = on,
            "meters" => a.show_meters = on,
            "status" => a.show_status = on,
            "spectrum" => a.show_spectrum = on,
            "animations" => a.animations = on,
            "folder" => open_folder(&micclean::config::data_dir()),
            "folder-vst" => open_folder(&micclean::config::data_dir().join("VST")),
            "coffee" => dialogs::link("https://buymeacoffee.com/ruptvra"),
            "add-dir" => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    a.vst_dirs.push(p.to_string_lossy().into_owned());
                    self.scan = None;
                }
            }
            "assistant" => self.start_wizard(),
            _ => {
                if let Some((op, index)) = k.split_once(':') {
                    let Ok(j) = index.parse::<usize>() else { return };
                    match op {
                        "capture" => s.capture = Some(j),
                        "clear" => {
                            if j == 0 {
                                a.hotkey_mute.clear()
                            } else {
                                a.hotkey_bypass.clear()
                            }
                            s.capture = None;
                            self.apply_hotkeys();
                        }
                        "dir" if j < a.vst_dirs.len() => {
                            a.vst_dirs.remove(j);
                            self.scan = None;
                        }
                        "delrule" if j < a.program_presets.len() => {
                            a.program_presets.remove(j);
                        }
                        "exe" if j < a.program_presets.len() => a.program_presets[j].exe = text.into(),
                        "rule" if j < a.program_presets.len() => a.program_presets[j].preset = text.into(),
                        _ => {}
                    }
                }
            }
        }
    }
}
