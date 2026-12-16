use super::graph::hz;
use super::{Field, model};
use micclean::fx::biquad::{BqParams, BqType, Width};
use micclean::fx::chain::{BlockCfg, GeqMode, Kind};
use micclean::fx::dynamics::CompParams;
use micclean::fx::geq;
use micclean::fx::vst::VstPlugin;
use std::collections::BTreeMap;
use std::sync::Arc;
pub fn subtitle(b: &BlockCfg, vst: &BTreeMap<u32, Arc<VstPlugin>>) -> String {
    match &b.kind {
        Kind::Aec { tuning } => {
            if tuning == "webrtc" {
                t!("WebRTC padrão", "WebRTC default").into()
            } else {
                t!("AEC3 equilibrado", "AEC3 balanced").into()
            }
        }
        Kind::Denoise { atten_db, .. } => tr!("atenuação até {atten_db:.0} dB", "up to {atten_db:.0} dB of reduction"),
        Kind::Preamp { gain_db } => format!("{gain_db:+.1} dB"),
        Kind::Filter { p } => {
            let g = if p.kind.has_gain() {
                format!("  {:+.1} dB", p.gain)
            } else {
                String::new()
            };
            format!("{}  {}{g}", p.kind.label(), hz(p.freq))
        }
        Kind::GraphicEq { mode, nodes } => match mode {
            GeqMode::Bands15 => t!("15 bandas", "15 bands").into(),
            GeqMode::Bands31 => t!("31 bandas", "31 bands").into(),
            GeqMode::Free => tr!("{} pontos", "{} points", nodes.len()),
        },
        Kind::Loudness { .. } => t!("segue o volume do Windows", "follows the Windows volume").into(),
        Kind::Convolution { file } => {
            if file.is_empty() {
                t!("nenhum arquivo", "no file").into()
            } else {
                file_stem(file)
            }
        }
        Kind::Delay { ms } => format!("{ms:.1} ms"),
        Kind::Limiter { ceiling_db, release_ms } => tr!(
            "teto {ceiling_db:.1} dB, release {release_ms:.0} ms",
            "ceiling {ceiling_db:.1} dB, release {release_ms:.0} ms"
        ),
        Kind::Compressor { p } => tr!(
            "{:.0} dB, {:.1}:1, make-up {:+.1} dB",
            "{:.0} dB, {:.1}:1, make-up {:+.1} dB",
            p.threshold_db,
            p.ratio,
            p.total_makeup()
        ),
        Kind::DeEsser { p } => tr!(
            "acima de {}, limiar {:.0} dB",
            "above {}, threshold {:.0} dB",
            hz(p.freq_hz),
            p.threshold_db
        ),
        Kind::Vst { library, .. } => vst
            .get(&b.id)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| file_stem(library)),
    }
}

pub fn file_stem(p: &str) -> String {
    std::path::Path::new(p)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}
fn band_label(f: f64) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}k", k.round())
        } else {
            format!("{k:.1}k")
        }
    } else {
        format!("{f:.0}")
    }
}

/// Blocos novos com valores de partida.
pub fn new_kind(k: usize) -> Kind {
    match k {
        0 => Kind::Preamp { gain_db: 0.0 },
        1 => Kind::Filter {
            p: BqParams {
                kind: BqType::Peak,
                freq: 1000.0,
                gain: 0.0,
                width: 1.41,
                width_kind: Width::Q,
                corner: false,
            },
        },
        2 => Kind::GraphicEq {
            mode: GeqMode::Bands15,
            nodes: geq::BANDS_15.iter().map(|&f| (f, 0.0)).collect(),
        },
        3 => Kind::Loudness {
            ref_level: 75.0,
            ref_offset: 75.0,
            attenuation: 1.0,
        },
        4 => Kind::Convolution { file: String::new() },
        5 => Kind::Delay { ms: 0.0 },
        6 => Kind::Limiter {
            ceiling_db: -1.5,
            release_ms: 50.0,
        },
        7 => Kind::Aec {
            tuning: "equilibrado".into(),
        },
        9 => Kind::Compressor { p: Default::default() },
        10 => Kind::DeEsser { p: Default::default() },
        _ => Kind::Denoise {
            atten_db: 100.0,
            post_filter: 0.0,
        },
    }
}

pub fn new_name(k: usize) -> &'static str {
    match k {
        0 => "Preamp",
        1 => t!("Filtro paramétrico", "Parametric filter"),
        2 => "GraphicEQ",
        3 => "Loudness correction",
        4 => t!("Convolução", "Convolution"),
        5 => "Delay",
        6 => t!("Limitador", "Limiter"),
        7 => t!("Cancelamento de eco (AEC)", "Echo cancellation (AEC)"),
        9 => "Compressor",
        10 => "De-esser",
        _ => t!("Redução de ruído (DeepFilterNet)", "Noise reduction (DeepFilterNet)"),
    }
}

pub const NEW_COUNT: usize = 11;

pub fn title(k: &Kind) -> &'static str {
    match k {
        Kind::Preamp { .. } => new_name(0),
        Kind::Filter { .. } => new_name(1),
        Kind::GraphicEq { .. } => new_name(2),
        Kind::Loudness { .. } => new_name(3),
        Kind::Convolution { .. } => new_name(4),
        Kind::Delay { .. } => new_name(5),
        Kind::Limiter { .. } => new_name(6),
        Kind::Aec { .. } => new_name(7),
        Kind::Denoise { .. } => new_name(8),
        Kind::Compressor { .. } => new_name(9),
        Kind::DeEsser { .. } => new_name(10),
        Kind::Vst { .. } => t!("Plugin VST", "VST plugin"),
    }
}

use super::fields::*;
use slint::SharedString;

// A mesma definição fornece os limites do controle e valida a edição antes de enviá-la ao motor.
pub fn controls(kind: &mut Kind, plugin: Option<&Arc<VstPlugin>>, vol: f64, key: &str, value: f32, text: &str) -> Vec<Field> {
    let mut rows = Vec::new();
    let i = value as usize;
    macro_rules! param {
        ($id:expr,$label:expr,$v:expr,$lo:expr,$hi:expr,$unit:expr,$log:expr,$d:expr) => {{
            if key == $id && value.is_finite() {
                $v = rounded(value, $lo, $hi, $d) as _;
            }
            rows.push(slider($id, $label, $v as f64, ($lo, $hi), $unit, $log, $d));
        }};
    }
    macro_rules! flag {
        ($id:expr,$label:expr,$v:expr) => {{
            if key == $id {
                $v = value != 0.;
            }
            rows.push(toggle($id, $label, $v));
        }};
    }
    match kind {
        Kind::Aec { tuning } => {
            rows.push(note(t!(
                "Remove do microfone o som que sai das suas caixas (jogo, Discord, música).",
                "Removes the sound of your speakers (game, Discord, music) from the mic."
            )));
            if key == "tuning" {
                *tuning = if i == 1 { "webrtc" } else { "equilibrado" }.into();
            }
            rows.push(choice(
                "tuning",
                "AEC3",
                [t!("Equilibrado", "Balanced"), t!("WebRTC padrão", "WebRTC default")],
                (*tuning == "webrtc") as usize,
            ));
        }
        Kind::Denoise { atten_db, .. } => {
            rows.push(note(t!(
                "DeepFilterNet 3. Valores menores deixam um pouco do ambiente e soam mais naturais.",
                "DeepFilterNet 3. Lower values keep a bit of the room and sound more natural."
            )));
            param!(
                "atten",
                t!("Atenuação máxima", "Max reduction"),
                *atten_db,
                6.,
                100.,
                " dB",
                false,
                0
            );
        }
        Kind::Preamp { gain_db } => param!("gain", t!("Ganho", "Gain"), *gain_db, -30., 30., " dB", false, 1),
        Kind::Delay { ms } => param!("ms", t!("Atraso", "Delay"), *ms, 0., 1000., " ms", false, 1),
        Kind::Limiter { ceiling_db, release_ms } => {
            param!("ceiling", t!("Teto", "Ceiling"), *ceiling_db, -24., 0., " dB", false, 1);
            param!("release", "Release", *release_ms, 5., 1000., " ms", true, 0);
        }
        Kind::Compressor { p } => {
            rows.push(note(t!(
                "Deixa a voz mais constante. O make-up devolve o volume.",
                "Evens out the voice. Make-up gain brings the level back."
            )));
            param!("threshold", t!("Limiar", "Threshold"), p.threshold_db, -60., 0., " dB", false, 1);
            param!("ratio", "Ratio", p.ratio, 1., 20., ":1", true, 1);
            param!("attack", "Attack", p.attack_ms, 0.1, 100., " ms", true, 1);
            param!("release", "Release", p.release_ms, 10., 1000., " ms", true, 0);
            param!("knee", "Knee", p.knee_db, 0., 24., " dB", false, 1);
            param!("makeup", "Make-up", p.makeup_db, -12., 24., " dB", false, 1);
            let auto = CompParams { auto_makeup: true, ..*p }.total_makeup() - p.makeup_db;
            flag!(
                "auto",
                tr!("Make-up automático (+{auto:.1} dB)", "Auto make-up (+{auto:.1} dB)"),
                p.auto_makeup
            );
        }
        Kind::DeEsser { p } => {
            rows.push(note(t!("Abaixa o chiado do S e do X.", "Tames harsh S and X sounds.")));
            param!("freq", t!("Frequência", "Frequency"), p.freq_hz, 2000., 12000., " Hz", true, 0);
            param!("threshold", t!("Limiar", "Threshold"), p.threshold_db, -60., 0., " dB", false, 1);
            param!("ratio", "Ratio", p.ratio, 1., 20., ":1", true, 1);
            param!("range", t!("Redução máxima", "Max reduction"), p.range_db, 0., 24., " dB", false, 1);
            flag!("split", t!("Só nos agudos (split)", "Highs only (split)"), p.split);
        }
        Kind::Loudness {
            ref_level,
            ref_offset,
            attenuation,
        } => {
            rows.push(note(tr!(
                "Volume do Windows agora {vol:.1} dB",
                "Current Windows volume {vol:.1} dB"
            )));
            param!("ref", "Reference level", *ref_level, -100., 100., " dB", false, 1);
            param!("offset", "Reference offset", *ref_offset, 0., 100., " dB", false, 1);
            param!("att", "Attenuation", *attenuation, 0., 1., "", false, 2);
        }
        Kind::Convolution { file } => {
            rows.push(note(t!(
                "Resposta ao impulso em .wav (primeiro canal, reamostrado para 48 kHz).",
                "Impulse response in .wav (first channel, resampled to 48 kHz)."
            )));
            rows.push(button("ir", t!("Escolher arquivo", "Choose file")));
            rows.push(note(file.as_str()));
        }
        Kind::Vst { library, .. } => {
            if let Some(p) = plugin {
                rows.push(note(tr!(
                    "{} entradas, {} saídas, latência {} amostras",
                    "{} inputs, {} outputs, latency {} samples",
                    p.n_in,
                    p.n_out,
                    p.latency
                )));
                if p.has_editor {
                    rows.push(button(
                        "editor",
                        if p.editor_open() {
                            t!("Janela aberta", "Window open")
                        } else {
                            t!("Abrir janela do plugin", "Open plugin window")
                        },
                    ));
                } else {
                    rows.push(note(t!(
                        "Este plugin não tem janela própria.",
                        "This plugin has no window of its own."
                    )));
                }
            }
            rows.push(note(library.as_str()));
            rows.push(button("vst-file", t!("Trocar arquivo", "Change file")));
        }
        Kind::Filter { p } => {
            if key == "type" && i < BqType::ALL.len() {
                p.kind = BqType::ALL[i];
                if !p.kind.is_shelf() && p.width_kind == Width::Slope {
                    p.width_kind = Width::Q;
                    p.width = 0.707;
                }
            }
            rows.push(choice(
                "type",
                t!("Tipo", "Type"),
                BqType::ALL.map(|k| k.label()),
                BqType::ALL.iter().position(|k| *k == p.kind).unwrap_or(0),
            ));
            param!("freq", t!("Frequência", "Frequency"), p.freq, 10., 22000., " Hz", true, 1);
            if p.kind.has_gain() {
                param!("gain", t!("Ganho", "Gain"), p.gain, -30., 30., " dB", false, 1);
            }
            let opts = if p.kind.is_shelf() {
                vec!["Q", "BW", "Slope"]
            } else {
                vec!["Q", "BW"]
            };
            if key == "mode" && i < opts.len() {
                p.width_kind = [Width::Q, Width::Bw, Width::Slope][i];
                p.width = [0.707, 1., 12.][i];
            }
            rows.push(choice(
                "mode",
                t!("Largura", "Width"),
                opts,
                match p.width_kind {
                    Width::Q => 0,
                    Width::Bw => 1,
                    Width::Slope => 2,
                },
            ));
            match p.width_kind {
                Width::Q => param!("width", "Q", p.width, 0.1, 30., "", true, 3),
                Width::Bw => param!("width", t!("Largura de banda", "Bandwidth"), p.width, 0.05, 5., " oct", true, 2),
                Width::Slope => param!("width", t!("Inclinação", "Slope"), p.width, 1., 24., " dB", false, 1),
            }
            if p.kind.is_shelf() {
                flag!("corner", t!("Modo DCX2496", "DCX2496 mode"), p.corner);
            }
        }
        Kind::GraphicEq { mode, nodes } => {
            match key {
                "geq" if i < 3 => {
                    let bands: &[f64] = match i {
                        0 => &geq::BANDS_15,
                        1 => &geq::BANDS_31,
                        _ => &[],
                    };
                    if !bands.is_empty() {
                        *nodes = bands
                            .iter()
                            .map(|&f| {
                                (
                                    f,
                                    if nodes.is_empty() {
                                        0.
                                    } else {
                                        (geq::gain_at(nodes, f) * 2.).round() / 2.
                                    },
                                )
                            })
                            .collect();
                    } else if nodes.is_empty() {
                        nodes.push((1000., 0.));
                    }
                    *mode = [GeqMode::Bands15, GeqMode::Bands31, GeqMode::Free][i];
                }
                "zero" => nodes.iter_mut().for_each(|n| n.1 = 0.),
                "band" => {
                    if let (Some(n), Ok(g)) = (nodes.get_mut(i), text.parse::<f64>()) {
                        if g.is_finite() {
                            n.1 = g.clamp(-18., 18.);
                        }
                    }
                }
                "node-add" => nodes.push(((nodes.last().map(|n| n.0).unwrap_or(500.) * 2.).min(22000.), 0.)),
                _ => {
                    if let Some((op, n)) = key.split_once(':') {
                        if let Ok(idx) = n.parse::<usize>() {
                            if idx < nodes.len() {
                                match op {
                                    "nf" => nodes[idx].0 = rounded(value, 10., 22000., 1),
                                    "ng" => nodes[idx].1 = rounded(value, -30., 30., 1),
                                    "del" if nodes.len() > 1 => {
                                        nodes.remove(idx);
                                    }
                                    _ => {}
                                }
                                nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
                            }
                        }
                    }
                }
            }
            rows.push(choice(
                "geq",
                "GraphicEQ",
                [
                    t!("15 bandas", "15 bands"),
                    t!("31 bandas", "31 bands"),
                    t!("Pontos livres", "Free points"),
                ],
                match mode {
                    GeqMode::Bands15 => 0,
                    GeqMode::Bands31 => 1,
                    GeqMode::Free => 2,
                },
            ));
            rows.push(button("zero", t!("Zerar", "Reset")));
            if *mode == GeqMode::Free {
                rows.push(note(t!(
                    "Arraste os pontos na curva. Duplo clique adiciona, botão direito remove.",
                    "Drag points on the curve. Double-click to add, right-click to remove."
                )));
                for (k, &(f, g)) in nodes.iter().enumerate() {
                    rows.push(slider(
                        &format!("nf:{k}"),
                        t!("Frequência", "Frequency"),
                        f,
                        (10., 22000.),
                        " Hz",
                        true,
                        1,
                    ));
                    rows.push(slider(&format!("ng:{k}"), t!("Ganho", "Gain"), g, (-30., 30.), " dB", false, 1));
                    rows.push(button(&format!("del:{k}"), t!("Remover", "Remove")));
                }
                rows.push(button("node-add", t!("Adicionar ponto", "Add point")));
            } else {
                rows.push(Field {
                    bands: model(nodes.iter().map(|n| n.1 as f32).collect()),
                    items: model(
                        nodes
                            .iter()
                            .enumerate()
                            .map(|(j, n)| {
                                if nodes.len() > 20 && j % 2 != 0 {
                                    SharedString::default()
                                } else {
                                    band_label(n.0).into()
                                }
                            })
                            .collect(),
                    ),
                    ..row("bands", "band", "")
                });
                rows.push(note(t!(
                    "Arraste as barras. Duplo clique volta a banda para 0 dB.",
                    "Drag the bars. Double-click resets a band to 0 dB."
                )));
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_factory_effect_has_controls_and_reading_does_not_change_it() {
        for i in 0..NEW_COUNT {
            let mut k = new_kind(i);
            let before = serde_json::to_string(&k).unwrap();
            let f = controls(&mut k, None, 0., "", 0., "");
            assert!(f.iter().any(|r| !r.key.is_empty()), "{}", new_name(i));
            assert_eq!(before, serde_json::to_string(&k).unwrap());
        }
    }
    #[test]
    fn edits_clamp_and_switch_band_counts() {
        let mut k = new_kind(0);
        controls(&mut k, None, 0., "gain", 50., "");
        assert!(matches!(k, Kind::Preamp { gain_db: 30. }));
        let mut eq = new_kind(2);
        controls(&mut eq, None, 0., "geq", 1., "");
        controls(&mut eq, None, 0., "band", 15., "-3.5");
        assert!(matches!(&eq,Kind::GraphicEq{nodes,..} if nodes.len()==31 && nodes[15].1== -3.5));
        controls(&mut eq, None, 0., "zero", 0., "");
        assert!(matches!(&eq,Kind::GraphicEq{nodes,..} if nodes.iter().all(|p|p.1==0.)));
    }
}
