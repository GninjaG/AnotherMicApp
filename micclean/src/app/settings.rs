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
            let mut btn = button(&format!("capture:{i}"), format!("{label}    {current}"));
            btn.value = (s.capture == Some(i)) as u8 as f32;
            f.push(btn);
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
        f.push(row("about", "", ""));
        f
    }
    pub(super) fn hotkey(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool) {
        let Some(i) = self.settings.capture else { return };
        use slint::platform::Key;
        if key == SharedString::from(Key::Escape).as_str() {
            self.settings.capture = None;
            self.apply_hotkeys();
            self.refresh_dialog();
            return;
        }
        let (hc, ha, hs) = sys::held_modifiers();
        let (ctrl, alt, shift) = (ctrl || hc, alt || ha, shift || hs);
        let Some(combo) = format_hotkey(key, ctrl, alt, shift) else {
            return;
        };
        if i == 0 {
            if self.cfg.app.hotkey_bypass.eq_ignore_ascii_case(&combo) {
                self.cfg.app.hotkey_bypass.clear();
            }
            self.cfg.app.hotkey_mute = combo;
        } else {
            if self.cfg.app.hotkey_mute.eq_ignore_ascii_case(&combo) {
                self.cfg.app.hotkey_mute.clear();
            }
            self.cfg.app.hotkey_bypass = combo;
        }
        self.settings.capture = None;
        self.apply_hotkeys();
        self.dirty_cfg = true;
        self.refresh_dialog();
    }
    pub(super) fn setting(&mut self, k: &str, v: f32, text: &str) {
        let a = &mut self.cfg.app;
        let d = &mut self.cfg.devices;
        let s = &mut self.settings;
        let on = v != 0.;
        let i = v as usize;
        match k {
            "mic" | "out" | "ref" | "mon" => {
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
                    _ => return,
                }
                self.backend.set_devices(d.clone());
                self.dirty_cfg = true;
            }
            "raw" => {
                d.mic_raw = on;
                self.backend.set_devices(d.clone());
                self.dirty_cfg = true;
            }
            "exclusive" => {
                d.out_exclusive = on;
                self.backend.set_devices(d.clone());
                self.dirty_cfg = true;
            }
            "volume" => {
                a.monitor_gain_db = rounded(v, -40., 12., 1);
                self.backend.set_monitor_gain(a.monitor_gain_db);
                self.dirty_cfg = true;
            }
            "low" => {
                a.low_latency = on;
                self.backend.set_low_latency(on);
                self.dirty_cfg = true;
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
                self.dirty_cfg = true;
            }
            "close" => {
                a.on_close = ["perguntar", "bandeja", "sair"][i.min(2)].into();
                self.dirty_cfg = true;
            }
            "lang" => {
                a.language = if on { "en" } else { "pt" }.into();
                i18n::set(&a.language);
                self.apply_hotkeys();
                self.dirty_cfg = true;
            }
            "auto" => {
                a.auto_preset = on;
                self.sys.set_focus_watch(on);
                if !on {
                    self.leave_auto();
                }
                self.dirty_cfg = true;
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
                self.dirty_cfg = true;
            }
            "updates" => {
                a.check_updates = on;
                self.dirty_cfg = true;
            }
            "curve" => {
                a.show_curve = on;
                self.dirty_cfg = true;
            }
            "meters" => {
                a.show_meters = on;
                self.dirty_cfg = true;
            }
            "status" => {
                a.show_status = on;
                self.dirty_cfg = true;
            }
            "spectrum" => {
                a.show_spectrum = on;
                self.dirty_cfg = true;
            }
            "animations" => {
                a.animations = on;
                self.dirty_cfg = true;
            }
            "folder" => open_folder(&micclean::config::data_dir()),
            "folder-vst" => open_folder(&micclean::config::data_dir().join("VST")),
            "add-dir" => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    a.vst_dirs.push(p.to_string_lossy().into_owned());
                    self.scan = None;
                    self.dirty_cfg = true;
                }
            }
            "assistant" => self.start_wizard(),
            _ => {
                if let Some((op, index)) = k.split_once(':') {
                    let Ok(j) = index.parse::<usize>() else { return };
                    match op {
                        "capture" if j <= 1 => {
                            if s.capture == Some(j) {
                                s.capture = None;
                                self.apply_hotkeys();
                            } else {
                                s.capture = Some(j);
                                self.sys.suspend_hotkeys();
                            }
                        }
                        "clear" if j <= 1 => {
                            if j == 0 {
                                a.hotkey_mute.clear();
                            } else {
                                a.hotkey_bypass.clear();
                            }
                            s.capture = None;
                            self.apply_hotkeys();
                            self.dirty_cfg = true;
                        }
                        "dir" if j < a.vst_dirs.len() => {
                            a.vst_dirs.remove(j);
                            self.scan = None;
                            self.dirty_cfg = true;
                        }
                        "delrule" if j < a.program_presets.len() => {
                            a.program_presets.remove(j);
                            self.dirty_cfg = true;
                        }
                        "exe" if j < a.program_presets.len() => {
                            a.program_presets[j].exe = text.into();
                            self.dirty_cfg = true;
                        }
                        "rule" if j < a.program_presets.len() => {
                            a.program_presets[j].preset = text.into();
                            self.dirty_cfg = true;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

fn format_hotkey(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<String> {
    use slint::platform::Key;
    let ch = key.chars().next()?;
    if key.len() == ch.len_utf8() {
        for ignored in [
            Key::Control,
            Key::ControlR,
            Key::Alt,
            Key::AltGr,
            Key::Shift,
            Key::ShiftR,
            Key::Meta,
            Key::MetaR,
            Key::CapsLock,
            Key::Return,
            Key::Escape,
        ] {
            if ch == char::from(ignored) {
                return None;
            }
        }
    }
    let named: Option<(&str, bool)> = if key.len() == ch.len_utf8() {
        match ch {
            c if c == char::from(Key::F1) => Some(("F1", true)),
            c if c == char::from(Key::F2) => Some(("F2", true)),
            c if c == char::from(Key::F3) => Some(("F3", true)),
            c if c == char::from(Key::F4) => Some(("F4", true)),
            c if c == char::from(Key::F5) => Some(("F5", true)),
            c if c == char::from(Key::F6) => Some(("F6", true)),
            c if c == char::from(Key::F7) => Some(("F7", true)),
            c if c == char::from(Key::F8) => Some(("F8", true)),
            c if c == char::from(Key::F9) => Some(("F9", true)),
            c if c == char::from(Key::F10) => Some(("F10", true)),
            c if c == char::from(Key::F11) => Some(("F11", true)),
            c if c == char::from(Key::F12) => Some(("F12", true)),
            c if c == char::from(Key::F13) => Some(("F13", true)),
            c if c == char::from(Key::F14) => Some(("F14", true)),
            c if c == char::from(Key::F15) => Some(("F15", true)),
            c if c == char::from(Key::F16) => Some(("F16", true)),
            c if c == char::from(Key::F17) => Some(("F17", true)),
            c if c == char::from(Key::F18) => Some(("F18", true)),
            c if c == char::from(Key::F19) => Some(("F19", true)),
            c if c == char::from(Key::F20) => Some(("F20", true)),
            c if c == char::from(Key::F21) => Some(("F21", true)),
            c if c == char::from(Key::F22) => Some(("F22", true)),
            c if c == char::from(Key::F23) => Some(("F23", true)),
            c if c == char::from(Key::F24) => Some(("F24", true)),
            c if c == char::from(Key::Insert) => Some(("Insert", true)),
            c if c == char::from(Key::Delete) => Some(("Delete", true)),
            c if c == char::from(Key::Home) => Some(("Home", true)),
            c if c == char::from(Key::End) => Some(("End", true)),
            c if c == char::from(Key::PageUp) => Some(("PageUp", true)),
            c if c == char::from(Key::PageDown) => Some(("PageDown", true)),
            c if c == char::from(Key::Pause) => Some(("Pause", true)),
            c if c == char::from(Key::ScrollLock) => Some(("ScrollLock", true)),
            c if c == char::from(Key::SysReq) => Some(("PrintScreen", true)),
            c if c == char::from(Key::Backspace) => Some(("Backspace", false)),
            c if c == char::from(Key::Space) => Some(("Space", false)),
            c if c == char::from(Key::Tab) || c == char::from(Key::Backtab) => Some(("Tab", false)),
            c if c == char::from(Key::UpArrow) => Some(("Up", false)),
            c if c == char::from(Key::DownArrow) => Some(("Down", false)),
            c if c == char::from(Key::LeftArrow) => Some(("Left", false)),
            c if c == char::from(Key::RightArrow) => Some(("Right", false)),
            _ => None,
        }
    } else {
        None
    };

    let (name, standalone) = if let Some((n, ok)) = named {
        (n.to_owned(), ok)
    } else if key.len() == ch.len_utf8() {
        let mapped: Option<String> = match ch {
            '\x01'..='\x1a' if ctrl => Some(((ch as u8 - 1 + b'A') as char).to_string()),
            'a'..='z' | 'A'..='Z' | '0'..='9' => Some(ch.to_ascii_uppercase().to_string()),
            '!' if shift => Some("1".into()),
            '@' if shift => Some("2".into()),
            '#' if shift => Some("3".into()),
            '$' if shift => Some("4".into()),
            '%' if shift => Some("5".into()),
            '^' | '¨' if shift => Some("6".into()),
            '&' if shift => Some("7".into()),
            '*' if shift => Some("8".into()),
            '(' if shift => Some("9".into()),
            ')' if shift => Some("0".into()),
            '_' if shift => Some("-".into()),
            '+' if shift => Some("=".into()),
            '¹' => Some("1".into()),
            '²' => Some("2".into()),
            '³' => Some("3".into()),
            '£' => Some("4".into()),
            '¢' => Some("5".into()),
            '¬' => Some("6".into()),
            '°' => Some("E".into()),
            '₢' => Some("C".into()),
            '-' | '=' | '[' | ']' | '\\' | ';' | '\'' | '`' | ',' | '.' | '/' => Some(ch.to_string()),
            _ => None,
        };
        (mapped?, false)
    } else {
        return None;
    };

    if !(ctrl || alt || shift || standalone) {
        return None;
    }
    let combo = format!(
        "{}{}{}{name}",
        if ctrl { "Ctrl+" } else { "" },
        if alt { "Alt+" } else { "" },
        if shift { "Shift+" } else { "" }
    );
    sys::parse_hotkey(&combo)?;
    Some(combo)
}

#[cfg(test)]
mod tests {
    use super::format_hotkey;
    use slint::platform::Key;

    #[test]
    fn hotkey_formatting_handles_modifiers_specials_and_abnt2() {
        assert_eq!(format_hotkey("m", true, true, false).as_deref(), Some("Ctrl+Alt+M"));
        assert_eq!(format_hotkey("\x01", true, false, false).as_deref(), Some("Ctrl+A"));
        assert_eq!(format_hotkey("!", true, false, true).as_deref(), Some("Ctrl+Shift+1"));
        assert_eq!(format_hotkey("¹", true, true, false).as_deref(), Some("Ctrl+Alt+1"));
        assert_eq!(format_hotkey("°", true, true, false).as_deref(), Some("Ctrl+Alt+E"));
        assert_eq!(format_hotkey("+", true, false, true).as_deref(), Some("Ctrl+Shift+="));
        assert_eq!(format_hotkey(&char::from(Key::F9).to_string(), false, false, false).as_deref(), Some("F9"));
        assert_eq!(format_hotkey(&char::from(Key::F13).to_string(), false, false, false).as_deref(), Some("F13"));
        assert_eq!(format_hotkey(&char::from(Key::Pause).to_string(), false, false, false).as_deref(), Some("Pause"));
        assert_eq!(format_hotkey(&char::from(Key::Insert).to_string(), false, false, false).as_deref(), Some("Insert"));
        assert_eq!(format_hotkey(&char::from(Key::Space).to_string(), true, false, false).as_deref(), Some("Ctrl+Space"));
        assert_eq!(format_hotkey("m", false, false, false), None);
        assert_eq!(format_hotkey(&char::from(Key::Control).to_string(), true, false, false), None);
        assert_eq!(format_hotkey(&char::from(Key::Return).to_string(), true, false, false), None);
    }
}
