//! Atualização pelos releases do GitHub: confere ao abrir e só instala se o usuário pedir.
use micclean::log;
use std::path::PathBuf;

pub const REPO: &str = "GninjaG/AnotherMicApp";
const ASSET: &str = "AMA.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub page: String,
    exe_url: String,
    size: u64,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Requisição HTTPS com o WinHTTP do Windows (proxy e certificados do sistema, segue redirecionamentos).
fn request<T>(method: &str, url: &str, read: impl FnOnce(*mut core::ffi::c_void) -> Result<T, String>) -> Result<T, String> {
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::PCWSTR;
    let rest = url.strip_prefix("https://").ok_or("só https")?;
    let (host, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let err = |w: &str| format!("{w}: {}", std::io::Error::last_os_error());
    unsafe {
        let ua = wide(&format!("AMA/{}", env!("CARGO_PKG_VERSION")));
        let s = H(WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if s.0.is_null() {
            return Err(err("WinHttpOpen"));
        }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 30_000);
        let h = wide(host);
        let c = H(WinHttpConnect(s.0, PCWSTR(h.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if c.0.is_null() {
            return Err(err("conexão"));
        }
        let (verb, p) = (wide(method), wide(&path));
        let r = H(WinHttpOpenRequest(
            c.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(p.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if r.0.is_null() {
            return Err(err("pedido"));
        }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(|e| e.to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| e.to_string())?;
        let mut code = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| e.to_string())?;
        if code != 200 {
            return Err(format!("HTTP {code}"));
        }
        read(r.0)
    }
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    use windows::Win32::Networking::WinHttp::*;
    request("GET", url, |r| unsafe {
        let mut out = Vec::new();
        loop {
            let mut n = 0u32;
            WinHttpQueryDataAvailable(r, &mut n).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let at = out.len();
            out.resize(at + n as usize, 0);
            let mut got = 0u32;
            WinHttpReadData(r, out[at..].as_mut_ptr() as *mut _, n, &mut got).map_err(|e| e.to_string())?;
            out.truncate(at + got as usize);
            if out.len() > 200 << 20 {
                return Err("resposta grande demais".into());
            }
        }
        Ok(out)
    })
}

pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map(|x| x.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

pub fn is_newer(tag: &str, current: &str) -> bool {
    matches!((parse_version(tag), parse_version(current)), (Some(a), Some(b)) if a > b)
}

// O link público aponta para a última release estável e independe da
// cota da API REST. HEAD segue o redirecionamento sem baixar o HTML.
fn latest_page() -> Result<String, String> {
    use windows::Win32::Networking::WinHttp::*;
    request("HEAD", &format!("https://github.com/{REPO}/releases/latest"), |r| unsafe {
        let mut url = [0u16; 2048];
        let mut bytes = std::mem::size_of_val(&url) as u32;
        WinHttpQueryOption(r, WINHTTP_OPTION_URL, Some(url.as_mut_ptr().cast()), &mut bytes)
            .map_err(|e| format!("URL da release: {e}"))?;
        let end = url.iter().position(|&c| c == 0).unwrap_or(url.len());
        String::from_utf16(&url[..end]).map_err(|e| e.to_string())
    })
}

fn release_from_page(page: String) -> Result<Release, String> {
    let base = format!("https://github.com/{REPO}/releases");
    let tag = page.strip_prefix(&format!("{base}/tag/")).ok_or("URL de release inesperada")?;
    let version = tag.strip_prefix('v').ok_or("tag de release inválida")?;
    if version.split('.').count() != 3
        || !version
            .split('.')
            .all(|part| part.bytes().all(|c| c.is_ascii_digit()) && part.parse::<u32>().is_ok())
    {
        return Err("tag de release inválida".into());
    }
    Ok(Release {
        exe_url: format!("{base}/download/{tag}/{ASSET}"),
        tag: tag.to_owned(),
        page,
        size: 0,
    })
}

// O workflow publica AMA.exe junto com o ZIP. Confere o binário antes de
// oferecer a atualização e preserva a validação de tamanho na instalação.
fn asset_size(url: &str) -> Result<u64, String> {
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::PCWSTR;
    request("HEAD", url, |r| unsafe {
        let mut size = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            r,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut size as *mut u32).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("tamanho do AMA.exe: {e}"))?;
        if !(1 << 20..=200 << 20).contains(&size) {
            return Err("tamanho inesperado do AMA.exe".into());
        }
        Ok(size.into())
    })
}

pub fn check() -> Result<Option<Release>, String> {
    let mut r = release_from_page(latest_page()?)?;
    if !is_newer(&r.tag, env!("CARGO_PKG_VERSION")) {
        log!("verificação de atualização concluída: {}", r.tag);
        return Ok(None);
    }
    r.size = asset_size(&r.exe_url)?;
    Ok(Some(r))
}

/// Baixa o exe novo e troca pelo atual. O antigo vai para `versoes_antigas\`. Retorna o caminho do exe.
pub fn install(r: &Release) -> Result<PathBuf, String> {
    let data = get(&r.exe_url)?;
    if data.len() < 1 << 20 || !data.starts_with(b"MZ") || (r.size > 0 && data.len() as u64 != r.size) {
        return Err("o arquivo baixado não parece o AMA.exe".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("pasta do exe")?.to_path_buf();
    let new = dir.join("AMA.exe.novo");
    std::fs::write(&new, &data).map_err(|e| format!("{}: {e}", new.display()))?;
    let olds = dir.join("versoes_antigas");
    std::fs::create_dir_all(&olds).map_err(|e| e.to_string())?;
    let old = olds.join(format!("AMA-{}-{}.exe", env!("CARGO_PKG_VERSION"), super::presets::chrono_stamp()));
    // o Windows deixa renomear o exe em uso
    std::fs::rename(&exe, &old).map_err(|e| format!("mover o exe atual: {e}"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("instalar: {e}"));
    }
    log!("atualizado para {}; versão anterior em {}", r.tag, old.display());
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn ao_vivo() {
        let r = release_from_page(latest_page().unwrap()).unwrap();
        println!("{}: {} bytes", r.tag, asset_size(&r.exe_url).unwrap());
    }

    #[test]
    fn versoes() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v1.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
    }

    #[test]
    fn le_release() {
        let r = release_from_page(format!("https://github.com/{REPO}/releases/tag/v0.5.1")).unwrap();
        assert_eq!(r.tag, "v0.5.1");
        assert_eq!(r.exe_url, format!("https://github.com/{REPO}/releases/download/v0.5.1/AMA.exe"));
    }

    #[test]
    fn rejeita_redirecionamentos_inesperados() {
        for tag in ["", "v0.5", "v1.0.0-beta", "v1.2.3/extra", "v1.2.3?x", "v1..2", "v1.2.3.4"] {
            assert!(release_from_page(format!("https://github.com/{REPO}/releases/tag/{tag}")).is_err());
        }
        assert!(release_from_page("https://github.com/outro/repo/releases/tag/v9.9.9".into()).is_err());
    }
}
