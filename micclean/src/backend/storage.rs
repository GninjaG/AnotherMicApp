use super::presets;
use micclean::config::Config;
use std::path::{Path, PathBuf};

fn copy_all(a: &Path, b: &Path) -> std::io::Result<()> {
    if a.is_dir() {
        std::fs::create_dir_all(b)?;
        for e in std::fs::read_dir(a)?.flatten() {
            copy_all(&e.path(), &b.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(a, b).map(|_| ())
    }
}

/// Leva ajustes, presets e log que ficavam ao lado do exe para a pasta de dados (só na primeira vez).
pub fn move_old_data(from: &Path, to: &Path) -> Vec<String> {
    let mut out = vec![];
    if from == to || to.join("ama.toml").exists() || !from.join("ama.toml").exists() {
        return out;
    }
    for n in ["ama.toml", "presets", "ama.log", "backups"] {
        let (a, b) = (from.join(n), to.join(n));
        if a.exists() && !b.exists() && (std::fs::rename(&a, &b).is_ok() || copy_all(&a, &b).is_ok()) {
            out.push(n.to_string());
        }
    }
    out
}

/// Primeira execução: ama.toml herda os ajustes do micclean (config.toml), se existir.
pub fn load_config(base: &Path) -> (Config, PathBuf) {
    let path = base.join("ama.toml");
    if !path.exists() {
        let old = ["config.toml", "micclean.toml"].iter().map(|n| base.join(n)).find(|p| p.exists());
        if let Some(t) = old.and_then(|o| std::fs::read_to_string(o).ok()) {
            if let Ok(mut c) = toml::from_str::<Config>(&t) {
                c.app.log_file = "ama.log".into();
                c.app.preset.clear();
                let _ = c.save(&path);
            }
        }
    }
    let cfg = Config::load_or_create(&path).unwrap_or_else(|e| {
        let bak = base.join(format!("ama.toml.invalido-{}", presets::chrono_stamp()));
        let _ = std::fs::rename(&path, &bak);
        eprintln!("ama.toml inválido ({e}), guardado em {}", bak.display());
        Config::default()
    });
    (cfg, path)
}
