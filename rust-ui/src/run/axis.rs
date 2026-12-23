//! Round steps and labels for the time and the scale of a plot.

/// A round distance for at most `count` steps over `range`.
pub(super) fn step(range: f64, count: f32) -> f64 {
    let raw = range / f64::from(count.max(1.));
    let base = 10f64.powf(raw.log10().floor());
    [1., 2., 5.].into_iter().map(|m| m * base).find(|step| *step >= raw * 0.999).unwrap_or(10. * base)
}

/// Digits after the point that tell multiples of `step` apart.
pub(super) fn digits(step: f64) -> usize {
    (-(step.log10() + 1e-9).floor()).clamp(0., 12.) as usize
}

pub(super) fn clock(at: f64, decimals: usize) -> String {
    // Round first, so that 59.99 does not become 0:60.
    let unit = 10f64.powi(decimals as i32);
    let at = (at.max(0.) * unit).round() / unit;
    let minutes = (at / 60.).floor();
    let width = if decimals == 0 { 2 } else { 3 + decimals };
    format!("{minutes}:{:0width$.decimals$}", at - minutes * 60.)
}

/// `text`, or as much as fits into this many letters.
pub(super) fn shorten(text: &str, letters: usize) -> String {
    if text.chars().count() <= letters {
        return text.into();
    }
    text.chars().take(letters.saturating_sub(1)).chain(['…']).collect()
}
