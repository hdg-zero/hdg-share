//! Textes affichés. Un nom de fichier, un nom d'appareil ou un message vient d'une autre machine : il est
//! nettoyé ici, à son arrivée, et nulle part ailleurs.

use url::Url;

/// Au-delà, un nom d'appareil est coupé.
pub(crate) const MAX_NAME: usize = 48;

/// Caractère sans dessin, ou qui change le sens de lecture : il permettrait à un nom d'en imiter un autre.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// Une seule ligne lisible, de `max` caractères au plus.
pub(crate) fn clean(text: &str, max: usize) -> String {
    let visible: String =
        text.chars().map(|c| if hidden(c) || c.is_whitespace() { ' ' } else { c }).collect();
    let mut line = visible.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(max) {
        line.truncate(end);
        line.push('…');
    }
    line
}

pub(crate) fn device_name(text: &str) -> String {
    let name = clean(text, MAX_NAME);
    if name.is_empty() { "Appareil sans nom".to_owned() } else { name }
}

/// Neutralise le balisage que le corps d'une notification accepte.
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["Kio", "Mio", "Gio", "Tio", "Pio"];
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // 1023,9 s'écrirait « 1024 » : l'unité suivante est plus lisible.
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(value < 10.0);
    format!("{value:.digits$} {}", UNITS[unit]).replace('.', ",")
}

/// « 1 fichier », « 3 fichiers ».
pub(crate) fn count(number: usize, noun: &str) -> String {
    format!("{number} {noun}{}", if number > 1 { "s" } else { "" })
}

/// Empreinte abrégée, à comparer à l'œil.
pub(crate) fn short_fingerprint(fingerprint: &str) -> String {
    let start: String = fingerprint.chars().take(8).collect();
    let (left, right) = start.split_at(start.len().min(4));
    format!("{left} {right}").trim().to_owned()
}

/// Texte reçu qui n'est rien d'autre qu'un lien.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub url: String,
    /// Ce que l'on en montre : l'adresse entière peut contenir un secret. Un nom de domaine imitant un autre
    /// par ses lettres apparaît sous sa forme « xn-- ».
    pub host: String,
}

impl Link {
    pub(crate) fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > 8192 || text.chars().any(|c| c.is_whitespace() || hidden(c)) {
            return None;
        }
        let url = Url::parse(text).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
        let host = clean(url.host_str()?, 80);
        Some(Self { url: url.into(), host })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_names_are_one_plain_line() {
        assert_eq!(clean("  Pixel\n\t 9\u{202e} Pro\u{200b} ", 40), "Pixel 9 Pro");
        assert_eq!(clean("abcdef", 3), "abc…");
        assert_eq!(device_name("\u{200b}\n"), "Appareil sans nom");
        assert_eq!(escape("<b>A&B</b>"), "&lt;b&gt;A&amp;B&lt;/b&gt;");
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(size(512), "512 o");
        assert_eq!(size(1536), "1,5 Kio");
        assert_eq!(size(1024 * 1024 - 1), "1,0 Mio");
        assert_eq!(size(5 * 1024 * 1024 * 1024), "5,0 Gio");
        assert_eq!(size(u64::MAX), "16384 Pio");
    }

    #[test]
    fn only_a_web_address_is_a_link() {
        let host = |text| Link::read(text).map(|link| link.host);
        assert_eq!(host(" https://example.org/a?jeton=1 \n"), Some("example.org".into()));
        assert_eq!(host("https://banque.fr@pirate.example/"), Some("pirate.example".into()));
        assert_eq!(host("https://аpple.com"), Some("xn--pple-43d.com".into()));
        for text in [
            "voir https://example.org",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "example.org",
            "ssh://hote",
        ] {
            assert!(Link::read(text).is_none(), "{text}");
        }
    }

    #[test]
    fn fingerprints_are_shortened() {
        assert_eq!(short_fingerprint("4F2A91C0FFFF"), "4F2A 91C0");
        assert_eq!(short_fingerprint(""), "");
    }
}
