//! Bandeja, atalhos globais, autostart, volume do Windows e janela.
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use micclean::log;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum SysEv {
    Show,
    Quit,
    Mute,
    Bypass,
    Preset(String),
    /// Programa em foco mudou (nome do exe em minúsculas).
    Focus(String),
}

pub fn icon_rgba(n: u32) -> Vec<u8> {
    // quadrado arredondado escuro com um coração de barras rosa
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    let s = n as f32 / 32.0;
    let k = 22.0 / 2.3;
    let w = 3.0;
    let bars: Vec<(f32, f32, f32)> = heart_bars()
        .iter()
        .map(|&(x, t, b)| (16.0 + x * k, 16.0 + t * k, 16.0 + b * k))
        .collect();
    let ss = 4;
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 / s + 0.5 / s, y as f32 / s + 0.5 / s);
            let r = 7.0;
            let dx = (fx - 16.0).abs() - (16.0 - r);
            let dy = (fy - 16.0).abs() - (16.0 - r);
            let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
            if d > 0.5 {
                px.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let a = ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
            let mut hit = 0;
            for j in 0..ss * ss {
                let qx = (x as f32 + ((j % ss) as f32 + 0.5) / ss as f32) / s;
                let qy = (y as f32 + ((j / ss) as f32 + 0.5) / ss as f32) / s;
                if bars.iter().any(|&(bx, t, b)| (qx - bx).abs() < w / 2.0 && qy > t && qy < b) {
                    hit += 1;
                }
            }
            let c = hit as f32 / (ss * ss) as f32;
            let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * c) as u8;
            px.extend_from_slice(&[mix(0x1f, 0xe2), mix(0x19, 0x4a), mix(0x1f, 0x76), a]);
        }
    }
    px
}

pub struct Tray {
    _icon: TrayIcon,
    pub mute: CheckMenuItem,
    pub bypass: CheckMenuItem,
    presets: Submenu,
    open: MenuItem,
    quit: MenuItem,
    preset_items: Vec<(CheckMenuItem, String)>,
}

pub struct Sys {
    pub rx: Receiver<SysEv>,
    tx: Sender<SysEv>,
    pub tray: Option<Tray>,
    hk: Option<GlobalHotKeyManager>,
    hk_ids: Arc<Mutex<(u32, u32)>>,
    hk_keys: Vec<HotKey>,
    preset_ids: Option<Arc<Mutex<Vec<(MenuId, String)>>>>,
    pub hwnd: Arc<AtomicIsize>,
    /// Estado `(ativo, parar)` da thread que acompanha o programa em foco.
    focus: Arc<(Mutex<(bool, bool)>, Condvar)>,
}

impl Sys {
    pub fn new() -> Sys {
        let (tx, rx) = channel();
        let t = tx.clone();
        let hk_ids: Arc<Mutex<(u32, u32)>> = Default::default();
        let ids = hk_ids.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            let (m, b) = *ids.lock().unwrap();
            let ev = if e.id == m && m != 0 {
                SysEv::Mute
            } else if e.id == b && b != 0 {
                SysEv::Bypass
            } else {
                return;
            };
            let _ = t.send(ev);
            super::wake();
        }));
        let focus: Arc<(Mutex<(bool, bool)>, Condvar)> = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let (f, t) = (focus.clone(), tx.clone());
        std::thread::Builder::new()
            .name("focus".into())
            .spawn(move || {
                let mut last = String::new();
                loop {
                    let (on, stop) = {
                        let mut g = f.0.lock().unwrap();
                        while !g.0 && !g.1 {
                            last.clear();
                            g = f.1.wait(g).unwrap();
                        }
                        *g
                    };
                    if stop {
                        return;
                    }
                    if on {
                        if let Some(exe) = foreground_exe() {
                            if exe != last {
                                last = exe.clone();
                                if t.send(SysEv::Focus(exe)).is_err() {
                                    return;
                                }
                                super::wake();
                            }
                        }
                    }
                    let mut g = f.0.lock().unwrap();
                    if !g.1 {
                        let (ng, _) = f.1.wait_timeout(g, std::time::Duration::from_millis(400)).unwrap();
                        g = ng;
                    }
                    if g.1 {
                        return;
                    }
                }
            })
            .ok();
        Sys {
            rx,
            tx,
            tray: None,
            hk: GlobalHotKeyManager::new().ok(),
            hk_ids,
            hk_keys: vec![],
            preset_ids: None,
            hwnd: Default::default(),
            focus,
        }
    }

    pub fn set_focus_watch(&self, on: bool) {
        let mut g = self.focus.0.lock().unwrap();
        g.0 = on;
        self.focus.1.notify_all();
    }

    pub fn stop_focus(&self) {
        let mut g = self.focus.0.lock().unwrap();
        g.1 = true;
        self.focus.1.notify_all();
    }

    pub fn build_tray(&mut self, presets: &[String], current: &str) {
        let menu = Menu::new();
        let open = MenuItem::new("", true, None);
        let mute = CheckMenuItem::new("", true, false, None);
        let bypass = CheckMenuItem::new("", true, false, None);
        let presets_m = Submenu::new("Preset", true);
        let quit = MenuItem::new("", true, None);
        let _ = menu.append(&open);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&mute);
        let _ = menu.append(&bypass);
        let _ = menu.append(&presets_m);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);
        let icon = Icon::from_rgba(icon_rgba(32), 32, 32).expect("icon");
        let Ok(ti) = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("AMA")
            .with_icon(icon)
            .build()
        else {
            log!("bandeja indisponível");
            return;
        };
        let (oid, mid, bid, qid) = (open.id().clone(), mute.id().clone(), bypass.id().clone(), quit.id().clone());
        let tx = self.tx.clone();
        let preset_ids: Arc<Mutex<Vec<(MenuId, String)>>> = Default::default();
        let hwnd = self.hwnd.clone();
        let pids = preset_ids.clone();
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            let ev = if e.id == oid {
                raise(hwnd.load(Relaxed));
                Some(SysEv::Show)
            } else if e.id == mid {
                Some(SysEv::Mute)
            } else if e.id == bid {
                Some(SysEv::Bypass)
            } else if e.id == qid {
                Some(SysEv::Quit)
            } else {
                pids.lock()
                    .unwrap()
                    .iter()
                    .find(|(i, _)| *i == e.id)
                    .map(|(_, n)| SysEv::Preset(n.clone()))
            };
            if let Some(ev) = ev {
                let _ = tx.send(ev);
                super::wake();
            }
        }));
        let tx = self.tx.clone();
        let hwnd = self.hwnd.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                raise(hwnd.load(Relaxed));
                let _ = tx.send(SysEv::Show);
                super::wake();
            }
        }));
        let mut t = Tray {
            _icon: ti,
            mute,
            bypass,
            presets: presets_m,
            open,
            quit,
            preset_items: vec![],
        };
        t.set_texts();
        t.set_presets(presets, current, &preset_ids);
        self.preset_ids = Some(preset_ids);
        self.tray = Some(t);
    }

    pub fn set_language(&mut self) {
        if let Some(t) = self.tray.as_mut() {
            t.set_texts();
        }
    }

    pub fn refresh_presets(&mut self, presets: &[String], current: &str) {
        if let (Some(t), Some(ids)) = (self.tray.as_mut(), self.preset_ids.as_ref()) {
            t.set_presets(presets, current, ids);
        }
    }

    /// (mutar, bypass). Retorna erro legível se algum atalho não registrou.
    pub fn set_hotkeys(&mut self, mute: &str, bypass: &str) -> Result<(), String> {
        let Some(m) = self.hk.as_ref() else {
            return Err(t!("atalhos globais indisponíveis", "global hotkeys unavailable").into());
        };
        let _ = m.unregister_all(&self.hk_keys);
        self.hk_keys.clear();
        let mut ids = (0, 0);
        let mut err = vec![];
        for (i, s) in [mute, bypass].iter().enumerate() {
            if s.trim().is_empty() {
                continue;
            }
            match parse_hotkey(s) {
                Some(hk) => match m.register(hk) {
                    Ok(()) => {
                        if i == 0 {
                            ids.0 = hk.id()
                        } else {
                            ids.1 = hk.id()
                        }
                        self.hk_keys.push(hk);
                    }
                    Err(e) => {
                        let e = e.to_string();
                        if e.contains("already registered") {
                            err.push(tr!(
                                "{s} já está em uso por outro programa. Escolha outro atalho.",
                                "{s} is already used by another program. Pick another hotkey."
                            ));
                        } else {
                            err.push(format!("{s}: {e}"));
                        }
                    }
                },
                None => err.push(tr!("{s}: atalho inválido", "{s}: invalid hotkey")),
            }
        }
        *self.hk_ids.lock().unwrap() = ids;
        if err.is_empty() { Ok(()) } else { Err(err.join("; ")) }
    }
}

impl Tray {
    fn set_texts(&mut self) {
        self.open.set_text(t!("Abrir AMA", "Open AMA"));
        self.mute.set_text(t!("Mutar mic", "Mute mic"));
        self.bypass.set_text(t!("Bypass (mic cru)", "Bypass (raw mic)"));
        self.quit.set_text(t!("Sair", "Quit"));
    }

    fn set_presets(&mut self, presets: &[String], current: &str, ids: &Mutex<Vec<(MenuId, String)>>) {
        for (it, _) in self.preset_items.drain(..) {
            let _ = self.presets.remove(&it);
        }
        let mut v = ids.lock().unwrap();
        v.clear();
        for p in presets {
            let it = CheckMenuItem::new(p, true, p == current, None);
            let _ = self.presets.append(&it);
            v.push((it.id().clone(), p.clone()));
            self.preset_items.push((it, p.clone()));
        }
    }
}

pub fn parse_hotkey(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in s.split('+').map(|p| p.trim()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= Modifiers::CONTROL,
            "alt" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "win" | "super" => mods |= Modifiers::META,
            k => code = key_code(k),
        }
    }
    Some(HotKey::new(Some(mods).filter(|m| !m.is_empty()), code?))
}

fn key_code(k: &str) -> Option<Code> {
    use Code::*;
    let letters = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU,
        KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    let digits = [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    let f = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    let b = k.as_bytes();
    if b.len() == 1 && b[0].is_ascii_lowercase() {
        return Some(letters[(b[0] - b'a') as usize]);
    }
    if b.len() == 1 && b[0].is_ascii_digit() {
        return Some(digits[(b[0] - b'0') as usize]);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
        return f.get(n.wrapping_sub(1)).copied();
    }
    match k {
        "pause" => Some(Pause),
        "insert" => Some(Insert),
        "home" => Some(Home),
        "end" => Some(End),
        "pageup" => Some(PageUp),
        "pagedown" => Some(PageDown),
        _ => None,
    }
}

fn startup_lnk() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup\AMA.lnk"))
}

pub fn set_autostart(on: bool) {
    let Some(lnk) = startup_lnk() else { return };
    if on {
        let exe = std::env::current_exe().unwrap_or_default();
        let esc = |s: &str| s.replace('\'', "''");
        let ps = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='--tray';$s.WorkingDirectory='{}';$s.Save()",
            esc(&lnk.to_string_lossy()),
            esc(&exe.to_string_lossy()),
            esc(&micclean::config::exe_dir().to_string_lossy())
        );
        use std::os::windows::process::CommandExt;
        let ok = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        log!("autostart: atalho em {} ({})", lnk.display(), if ok { "ok" } else { "falhou" });
    } else if lnk.exists() {
        let _ = std::fs::remove_file(&lnk);
        log!("autostart: atalho removido");
    }
}

/// Volume mestre da reprodução padrão em dB (usado pelo Loudness correction, como no EAPO).
pub fn master_volume_db() -> Option<f64> {
    VolWatcher::default().get()
}

#[derive(Default)]
pub struct VolWatcher {
    ep: Option<(u64, windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume)>,
}

impl VolWatcher {
    pub fn get(&mut self) -> Option<f64> {
        use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
        use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        let h = micclean::audio::hotplug();
        if let Some((eh, ref vol)) = self.ep {
            if eh == h {
                if let Ok(v) = unsafe { vol.GetMasterVolumeLevel() } {
                    return Some(v as f64);
                }
            }
            self.ep = None;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
            let v = vol.GetMasterVolumeLevel().ok()? as f64;
            self.ep = Some((h, vol));
            Some(v)
        }
    }
}

pub fn hwnd_of(cc: &slint::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn exe_of_window(h: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().to_lowercase())
    }
}

/// Exe do programa em foco, em minúsculas (ex.: "cs2.exe").
pub fn foreground_exe() -> Option<String> {
    let h = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if h.0.is_null() {
        return None;
    }
    exe_of_window(h)
}

/// Programas com janela visível agora (para escolher em Ajustes).
pub fn window_programs() -> Vec<String> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::BOOL;
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(l.0 as *mut Vec<HWND>);
            if IsWindowVisible(h).as_bool()
                && GetWindowTextLengthW(h) > 0
                && GetWindow(h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true)
            {
                v.push(h);
            }
        }
        BOOL(1)
    }
    let mut hs: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
    }
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase()));
    let mut v: Vec<String> = hs
        .into_iter()
        .filter_map(exe_of_window)
        .filter(|e| Some(e) != own.as_ref() && e != "explorer.exe" && e != "applicationframehost.exe" && e != "textinputhost.exe")
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Mostra a janela direto pelo Win32 (funciona mesmo com o Slint parado enquanto oculto).
pub fn raise(h: isize) {
    if h == 0 {
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::*;
    let h = windows::Win32::Foundation::HWND(h as *mut std::ffi::c_void);
    unsafe {
        let _ = ShowWindow(h, SW_SHOW);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn dark_title(hwnd: isize) {
    if hwnd != 0 {
        micclean::fx::vst::dark_title(windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void));
    }
}

pub fn heart_bars() -> &'static [(f32, f32, f32); 5] {
    static B: std::sync::OnceLock<[(f32, f32, f32); 5]> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let mut out = [(0.0, 0.0, 0.0); 5];
        for (k, o) in out.iter_mut().enumerate() {
            let u = (k as f32 - 2.0) * 0.5;
            let x = u * 0.92;
            let inside = |y: f32| (x * x + y * y - 1.0).powi(3) - x * x * y * y * y <= 0.0;
            let ys: Vec<f32> = (0..=400).map(|i| -1.2 + 2.6 * i as f32 / 400.0).filter(|&y| inside(y)).collect();
            let (lo, hi) = (ys[0], ys[ys.len() - 1]);
            *o = (x, -(hi - 0.12), -(lo - 0.12));
        }
        out
    })
}

// A janela do Slint pode não existir na bandeja. A segunda instância sinaliza a primeira.
pub struct ShowRequest(windows::Win32::Foundation::HANDLE);
impl ShowRequest {
    pub fn listen() -> Option<Self> {
        use windows::Win32::System::Threading::CreateEventW;
        unsafe {
            CreateEventW(None, false, false, windows::core::w!("Local\\AMA_ShowWindow"))
                .ok()
                .map(Self)
        }
    }
    pub fn signal() {
        use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
        if let Ok(handle) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, windows::core::w!("Local\\AMA_ShowWindow")) } {
            let event = Self(handle);
            unsafe {
                let _ = SetEvent(event.0);
            }
        }
    }
    pub fn take(&self) -> bool {
        unsafe { windows::Win32::System::Threading::WaitForSingleObject(self.0, 0) == windows::Win32::Foundation::WAIT_OBJECT_0 }
    }
}
impl Drop for ShowRequest {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
