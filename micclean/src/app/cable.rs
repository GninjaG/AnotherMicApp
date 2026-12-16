//! Buffer interno do VB-Cable (Max Latency). O driver lê do registro ao iniciar.
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const KEY: PCWSTR = w!(r"SOFTWARE\VB-Audio\Cable");
pub const ARG: &str = "--cable-latency";
pub const CHOICES: [u32; 4] = [512, 1024, 2048, 7168];
const NO_WINDOW: u32 = 0x0800_0000;

fn read_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
    };
    (r == ERROR_SUCCESS).then_some(v)
}

fn read_sz(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut n = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut n),
        )
    };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

/// (latência em amostras, taxa interna)
pub fn read() -> Option<(u32, u32)> {
    let lat = read_dword(KEY, w!("VBAudioCableWDM_Latency"))?;
    Some((lat, read_dword(KEY, w!("VBAudioCableWDM_SR")).unwrap_or(48000)))
}

fn run(cmd: &str, args: &[&str]) -> Result<i32, String> {
    use std::os::windows::process::CommandExt;
    let s = std::process::Command::new(cmd)
        .args(args)
        .creation_flags(NO_WINDOW)
        .status()
        .map_err(|e| format!("{cmd}: {e}"))?;
    Ok(s.code().unwrap_or(-1))
}

fn backups() -> std::path::PathBuf {
    let dir = micclean::config::data_dir().join("backups");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn note(s: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(backups().join("vbcable.log"))
    {
        let _ = writeln!(f, "{} {s}", super::presets::chrono_stamp());
    }
}

fn instance() -> Option<String> {
    let id = read_sz(w!(r"SYSTEM\CurrentControlSet\Services\VBAudioVACMME\Enum"), w!("0"));
    if id.is_none() {
        note("instância do VB-Cable não encontrada");
    }
    id
}

fn pnp(verb: &str, id: &str) -> Result<i32, String> {
    let r = run("pnputil", &[verb, id]);
    note(&format!("pnputil {verb} {id}: {r:?}"));
    r
}

fn restart_device() -> i32 {
    let Some(id) = instance() else { return 2 };
    if pnp("/restart-device", &id) == Ok(0) { 0 } else { 2 }
}

/// O VB-Cable não aceita /restart-device; desativar e reativar faz o driver recarregar.
fn cycle_device() -> i32 {
    let Some(id) = instance() else { return 2 };
    let off = pnp("/disable-device", &id);
    std::thread::sleep(std::time::Duration::from_millis(500));
    // reativa sempre, para nunca deixar o cabo desligado
    let on = pnp("/enable-device", &id);
    if off == Ok(0) && on == Ok(0) { 0 } else { 2 }
}

/// Para o áudio do Windows (que segura o driver), recarrega o VB-Cable e liga de novo.
fn force_restart() -> i32 {
    note(&format!(
        "parar AudioEndpointBuilder: {:?}",
        run("net", &["stop", "AudioEndpointBuilder", "/y"])
    ));
    let r = cycle_device();
    for svc in ["AudioEndpointBuilder", "Audiosrv"] {
        note(&format!("iniciar {svc}: {:?}", run("net", &["start", svc])));
    }
    r
}

/// Roda no processo elevado. 0 = aplicado, 2 = gravado mas precisa reiniciar o PC, 1 = erro.
pub fn elevated_main(n: &str) -> i32 {
    if n == "force" {
        return force_restart();
    }
    let Ok(n) = n.parse::<u32>() else { return 1 };
    if !CHOICES.contains(&n) {
        return 1;
    }
    let dir = backups();
    let bak = dir.join(format!("vbcable-{}.reg", super::presets::chrono_stamp()));
    if run("reg", &["export", r"HKLM\SOFTWARE\VB-Audio\Cable", &bak.to_string_lossy(), "/y"]) != Ok(0) {
        return 1;
    }
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("VBAudioCableWDM_Latency"),
            REG_DWORD.0,
            Some(&n as *const u32 as *const _),
            4,
        )
    };
    if r != ERROR_SUCCESS {
        return 1;
    }
    note(&format!("latência {n} gravada"));
    restart_device()
}

/// Abre o aviso do Windows e espera o processo elevado.
pub fn apply(arg: String) -> Result<i32, String> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::*;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(format!("{ARG} {arg}"));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() {
            let e = GetLastError();
            return Err(if e == ERROR_CANCELLED {
                "cancelado".into()
            } else {
                format!("{e:?}")
            });
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        Ok(code as i32)
    }
}
