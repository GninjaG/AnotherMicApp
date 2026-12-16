use super::*;
pub fn row(kind: &str, key: &str, label: impl Into<SharedString>) -> Field {
    Field {
        kind: kind.into(),
        key: key.into(),
        label: label.into(),
        ..Default::default()
    }
}
pub fn button(key: &str, label: impl Into<SharedString>) -> Field {
    row("button", key, label)
}
pub fn note(label: impl Into<SharedString>) -> Field {
    row("note", "", label)
}
pub fn section(label: &str) -> Field {
    row("section", "", label)
}
pub fn input(key: &str, label: &str, s: &str) -> Field {
    Field {
        text: s.into(),
        ..row("input", key, label)
    }
}
pub fn toggle(key: &str, label: impl Into<SharedString>, v: bool) -> Field {
    Field {
        value: v as u8 as f32,
        ..row("toggle", key, label)
    }
}
pub fn choice(key: &str, label: &str, list: impl IntoIterator<Item = impl Into<SharedString>>, idx: usize) -> Field {
    Field {
        items: model(list.into_iter().map(Into::into).collect()),
        value: idx as f32,
        ..row("choice", key, label)
    }
}
pub fn slider(key: &str, label: &str, value: f64, range: (f64, f64), unit: &str, log: bool, d: usize) -> Field {
    Field {
        value: value as f32,
        lo: range.0 as f32,
        hi: range.1 as f32,
        unit: unit.into(),
        logarithmic: log,
        decimals: d as i32,
        text: format!("{value:.d$}").into(),
        ..row("slider", key, label)
    }
}
pub fn rounded(value: f32, lo: f64, hi: f64, d: usize) -> f64 {
    let scale = 10f64.powi(d as i32);
    ((value as f64 * scale).round() / scale).clamp(lo, hi)
}
