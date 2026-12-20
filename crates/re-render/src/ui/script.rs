//! RTL-Setzung & Zeilenumbruch (M21-8) — reines Layout ohne Atlas.
//!
//! Die Übersetzungs-Tabellen (`re_platform::l10n`) liefern den Text in
//! logischer Reihenfolge; auf dem Schirm will er in visueller. Dieses
//! Modul legt die zwei reinen Layout-Werkzeuge dazu hin:
//! [`visuelle_reihenfolge`] (Unicode-Bidi, abgespeckt auf die Stufen
//! 0..2 ohne Steuerungszeichen — für Spiel-UI-Text die ganze Welt)
//! und [`umbreche`] (Zeilenumbruch, der lateinische Wörter in Ruhe
//! läßt, CJK ohne Leerzeichen bricht und die grobe Kinsoku-Höflichkeit
//! kennt: schließende Zeichen stehen nie am Zeilenanfang, öffnende
//! nie am Zeilenende).
//!
//! Beides kennt keine Schrift und keine GPU: die Zeichenbreiten
//! kommen als Schluss herein, Glyphen besorgt das Spiel selbst — mit
//! `Katalog::zeichen_vorrat` (re-platform) als Futter fürs Atlas.

/// Bidi-Klassen — auf das für Spieltexte Relevante gestutzt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Klasse {
    /// linksläufige Starkzeichen (lateinisch, kyrillisch, CJK, …)
    L,
    /// hebräisch
    R,
    /// arabisch (und Verwandte)
    Al,
    /// arabisch-indische Ziffern
    An,
    /// normale Ziffern
    En,
    /// neutral (Leerzeichen, Interpunktion, …)
    On,
}

fn klasse(c: char) -> Klasse {
    match c as u32 {
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => Klasse::R,
        // arabisch-indische Ziffern vor dem Arabisch-Block prüfen —
        // sie liegen mitten darin.
        0x0660..=0x0669 | 0x06F0..=0x06F9 => Klasse::An,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Klasse::Al
        }
        0x0030..=0x0039 => Klasse::En,
        _ if c.is_alphabetic() => Klasse::L,
        _ => Klasse::On,
    }
}

/// UBA W7: Ziffern, deren nächstes Starkzeichen rechtsläufig ist,
/// laufen als AN mit — sonst wie L.
fn ziffer_als_an(z: &[char], i: usize) -> bool {
    let naechstes = (0..i)
        .rev()
        .find(|&k| matches!(klasse(z[k]), Klasse::L | Klasse::R | Klasse::Al));
    matches!(
        naechstes.map(|k| klasse(z[k])),
        Some(Klasse::R) | Some(Klasse::Al)
    )
}

/// Stufe eines Zeichens (0..=2), Basen 0 (ltr) oder 1 (rtl).
fn stufe(k: Klasse, als_an: bool, base: u8) -> u8 {
    let gerade = base.is_multiple_of(2);
    match k {
        Klasse::L => {
            if gerade {
                base
            } else {
                base + 1
            }
        }
        Klasse::R | Klasse::Al => {
            if gerade {
                base + 1
            } else {
                base
            }
        }
        Klasse::An => {
            if gerade {
                base + 2
            } else {
                base
            }
        }
        Klasse::En => {
            if als_an {
                stufe(Klasse::An, false, base)
            } else {
                stufe(Klasse::L, false, base)
            }
        }
        Klasse::On => base,
    }
}

/// Spiegelpaarung für ungerade Stufen (UBA L4, Subset).
fn spiegel(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '‹' => '›',
        '›' => '‹',
        '«' => '»',
        '»' => '«',
        '\u{2018}' => '\u{2019}',
        '\u{2019}' => '\u{2018}',
        '\u{201c}' => '\u{201d}',
        '\u{201d}' => '\u{201c}',
        '⟨' => '⟩',
        '⟩' => '⟨',
        '≤' => '≥',
        '≥' => '≤',
        '←' => '→',
        '→' => '←',
        '（' => '）',
        '）' => '（',
        '［' => '］',
        '］' => '［',
        '【' => '】',
        '】' => '【',
        '《' => '》',
        '》' => '《',
        '〈' => '〉',
        '〉' => '〈',
        _ => c,
    }
}

/// Richtung und Stufe des nächsten Starkzeichens von `i` aus (für die
/// Neutral-Auflösung); `stufen` trägt die links schon berechneten.
fn nachbar(z: &[char], stufen: &[u8], i: usize, links: bool, base: u8) -> (Option<bool>, u8) {
    let reichweite: Box<dyn Iterator<Item = usize> + '_> = if links {
        Box::new((0..i).rev())
    } else {
        Box::new((i + 1)..z.len())
    };
    for k in reichweite {
        match klasse(z[k]) {
            Klasse::L => {
                let s = if links {
                    stufen[k]
                } else {
                    stufe(Klasse::L, false, base)
                };
                return (Some(false), s);
            }
            Klasse::R | Klasse::Al => {
                let s = if links { stufen[k] } else { base | 1 };
                return (Some(true), s);
            }
            Klasse::An => {
                let s = if links {
                    stufen[k]
                } else {
                    stufe(Klasse::An, false, base)
                };
                return (Some(true), s);
            }
            Klasse::En => {
                // EN-as-AN ist rechtsläufig (auch auf Stufe 2), EN als
                // L linksläufig — Richtung ist hier nicht Stufen-Parität.
                let als_an = ziffer_als_an(z, k);
                let s = stufe(Klasse::En, als_an, base);
                return (Some(als_an), s);
            }
            Klasse::On => {}
        }
    }
    (None, base)
}

/// Logische Reihenfolge → visuelle Reihenfolge (ein String zum
/// Durchreichen an `Ui::text_*`). `para_rtl` entspricht der
/// Absatzrichtung (`l10n::Richtung::Rtl`).
///
/// Vereinfacht gegenüber UAX#9: keine expliziten Bidi-Steuerzeichen,
/// Stufen nur 0..2 — für Spiel- und Menütexte ausreichend, für einen
/// vollwertigen Text-Processor nicht (die Bild-Naht zeigt es ehrlich).
pub fn visuelle_reihenfolge(text: &str, para_rtl: bool) -> String {
    let base: u8 = if para_rtl { 1 } else { 0 };
    let z: Vec<char> = text.chars().collect();
    let mut stufen: Vec<u8> = Vec::with_capacity(z.len());
    for i in 0..z.len() {
        stufen.push(match klasse(z[i]) {
            Klasse::On => {
                // N1/N2 grob: gleiche Nachbar-Richtung ⇒ die ihre
                // (flachere) Stufe, sonst die Basis.
                let (l_dir, l_st) = nachbar(&z, &stufen, i, true, base);
                let (r_dir, r_st) = nachbar(&z, &stufen, i, false, base);
                match (l_dir, r_dir) {
                    (Some(a), Some(b)) if a == b => l_st.min(r_st),
                    _ => base,
                }
            }
            Klasse::En => stufe(Klasse::En, ziffer_als_an(&z, i), base),
            k => stufe(k, false, base),
        });
    }
    let oberste = stufen.iter().copied().max().unwrap_or(0);
    let mut linie: Vec<(char, u8)> = z.into_iter().zip(stufen).collect();
    // L2: von der obersten Stufe abwärts jedes zusammenhängende
    // Stück mit Stufe ≥ lvl umkehren.
    for lvl in (1..=oberste).rev() {
        let mut i = 0;
        while i < linie.len() {
            if linie[i].1 >= lvl {
                let mut j = i;
                while j < linie.len() && linie[j].1 >= lvl {
                    j += 1;
                }
                linie[i..j].reverse();
                i = j;
            } else {
                i += 1;
            }
        }
    }
    // L4: ungerade Stufen spiegeln.
    linie
        .into_iter()
        .map(|(c, s)| if s % 2 == 1 { spiegel(c) } else { c })
        .collect()
}

/// Ist das Zeichen ein ostasiatisches Wortzeichen (bruch-freudig)?
fn ist_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xA960..=0xA97F | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x20000..=0x2FA1F)
}

/// Schließende Zeichen wollen nicht am Zeilenanfang stehen.
const SCHLIESSEND: &[char] = &[
    ')', ']', '}', '>', ',', '.', ':', ';', '!', '?', '\'', '、', '。', '，', '：', '；', '？',
    '！', '〉', '》', '」', '』', '】', 'ー', '〜', '々', '・', '％',
];

/// Öffnende Zeichen dürfen nicht am Zeilenende einsam stehen.
const OEFFNEND: &[char] = &[
    '(', '[', '{', '<', '‹', '«', '\u{2018}', '\u{201c}', '〈', '《', '「', '『', '【', '（', '［',
];

/// Darf zwischen `a` und `b` eine Zeilengrenze stehen?
fn erlaubnis(a: char, b: char) -> bool {
    if matches!(a, ' ' | '\t') {
        return true; // nach Leerraum immer
    }
    if matches!(b, ' ' | '\t') || OEFFNEND.contains(&a) || SCHLIESSEND.contains(&b) {
        return false; // Wort und sein Anhang bleiben zusammen
    }
    ist_cjk(a) || ist_cjk(b) // CJK bricht bereitwillig, sonst nur an Wörtern
}

fn heil(w: f32) -> f32 {
    if w.is_finite() {
        w.max(0.0)
    } else {
        0.0
    }
}

/// Text in Zeilen von höchstens `max_weite` Pixeln brechen. Die
/// Zeichenbreiten kommen per Schluss herein (z. B. aus dem
/// `FontAtlas`); harte Umbrüche (`\n`) bleiben Zeilengrenzen, der
/// verbrauchte Zeilenleerraum verrinnt. Ein einzelnes zeilenfüllendes
/// Ungetüm wird hart getrennt statt überzulaufen.
pub fn umbreche(text: &str, max_weite: f32, breite: impl Fn(char) -> f32) -> Vec<String> {
    let max = heil(max_weite);
    let mut zeilen = Vec::new();
    for absatz in text.split('\n') {
        let z: Vec<char> = absatz.chars().collect();
        if z.is_empty() {
            zeilen.push(String::new());
            continue;
        }
        let ws: Vec<f32> = z.iter().map(|c| heil(breite(*c))).collect();
        let mut sum = vec![0.0f32; ws.len() + 1];
        for i in 0..ws.len() {
            sum[i + 1] = sum[i] + ws[i];
        }
        let trim_end = |ende: usize| -> usize {
            let mut e = ende;
            while e > 0 && matches!(z[e - 1], ' ' | '\t') {
                e -= 1;
            }
            e
        };
        let mut anfang = 0usize;
        let mut i = 0usize;
        let mut kandidat: Option<usize> = None;
        while i < z.len() {
            // führender Leerraum der neuen Zeile verpufft
            if i == anfang && matches!(z[i], ' ' | '\t') {
                anfang += 1;
                i += 1;
                continue;
            }
            if sum[i + 1] - sum[anfang] <= max {
                if i + 1 < z.len() && erlaubnis(z[i], z[i + 1]) {
                    kandidat = Some(i + 1);
                }
                i += 1;
                continue;
            }
            // Überlauf an i: Kandidat oder Hartschnitt.
            match kandidat.take().filter(|k| trim_end(*k) > anfang) {
                Some(k) => {
                    zeilen.push(z[anfang..trim_end(k)].iter().collect());
                    anfang = k;
                    i = k;
                }
                None => {
                    if trim_end(i) <= anfang {
                        // Einzelzeichen breiter als jede Zeile (oder die
                        // Zeile besteht nur aus aufgespartem Leerraum):
                        // notdürftig ein Zeichen durchlassen.
                        zeilen.push(z[i..i + 1].iter().collect());
                        anfang = i + 1;
                        i += 1;
                    } else {
                        zeilen.push(z[anfang..trim_end(i)].iter().collect());
                        anfang = i;
                    }
                }
            }
        }
        if trim_end(z.len()) > anfang {
            zeilen.push(z[anfang..trim_end(z.len())].iter().collect());
        }
    }
    zeilen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn klassen_treffen_die_schriften() {
        assert_eq!(klasse('a'), Klasse::L);
        assert_eq!(klasse('א'), Klasse::R);
        assert_eq!(klasse('م'), Klasse::Al);
        assert_eq!(klasse('٣'), Klasse::An);
        assert_eq!(klasse('3'), Klasse::En);
        assert_eq!(klasse(' '), Klasse::On);
        assert_eq!(klasse('漢'), Klasse::L); // CJK ist linksläufig-stark
    }

    #[test]
    fn ltr_absatz_kehrt_nur_die_rechten_inseln() {
        assert_eq!(visuelle_reihenfolge("abc def", false), "abc def");
        // Eine arabische Insel wird umgekehrt, ihre Stellung behält sie.
        assert_eq!(
            visuelle_reihenfolge("abc مرحبا def", false),
            "abc ابحرم def"
        );
        assert_eq!(visuelle_reihenfolge("", false), "");
    }

    #[test]
    fn ziffern_an_der_insel_wandern_nach_links() {
        // Klassischer Bidi-Fall: die Zahl folgt im Lesefluss nach dem
        // arabischen Wort — visuell liegt sie links davon (dafür gibt
        // es erst RLM/RLI als Pflaster).
        assert_eq!(visuelle_reihenfolge("مرحبا 123", false), "123 ابحرم");
        // Vor dem Wort stehende Ziffern bleiben vorn rechtsläufig.
        assert_eq!(visuelle_reihenfolge("123 مرحبا", false), "123 ابحرم");
    }

    #[test]
    fn rtl_absatz_kehrt_die_laeufe_und_laesst_woerter_ruhen() {
        // RTL-Absatz: die lateinische Insel bleibt heil, wandert aber
        // nach links vorn.
        assert_eq!(visuelle_reihenfolge("مرحبا world", true), "world ابحرم");
        assert_eq!(visuelle_reihenfolge("مرحبا", true), "ابحرم");
    }

    #[test]
    fn klammern_wandern_und_spiegeln() {
        // Klammerpaar um ein lateinisches Wort im RTL-Absatz:
        // vertauscht und gespiegelt — die Klammer umschließt weiter.
        assert_eq!(visuelle_reihenfolge("(abc)", true), "(abc)");
        // Arabische Insel mit Klammern im LTR-Absatz: die Klammer
        // trägt Stufe 0 und spiegelt nicht — die Insel dreht sich.
        assert_eq!(visuelle_reihenfolge("(مرحبا)", false), "(ابحرم)");
    }

    #[test]
    fn hebraeische_insel_und_pure_laeufe() {
        assert_eq!(visuelle_reihenfolge("say שלום ok", false), "say םולש ok");
        // Hebräische Zahl: W7 ⇒ Stufe wie AN, Ziffernfolge heil.
        assert_eq!(visuelle_reihenfolge("א 1", true), "1 א");
    }

    fn immer(_c: char) -> f32 {
        10.0
    }

    #[test]
    fn lateinische_woerter_brechen_an_leerstellen() {
        let z = umbreche("alpha beta gamma", 7.0, |_| 1.0);
        assert_eq!(z, vec!["alpha", "beta", "gamma"]);
        // Exakte Breite läuft nicht über.
        let z = umbreche("ab cd", 5.0, |_| 1.0);
        assert_eq!(z, vec!["ab cd"], "fünf Breiten auf fünf Platz");
    }

    #[test]
    fn langes_ungetuem_wird_hart_getrennt() {
        let z = umbreche("abcdefgh", 3.0, |_| 1.0);
        assert_eq!(z, vec!["abc", "def", "gh"]);
        let z = umbreche("x", 0.0, |_| 5.0);
        assert_eq!(z, vec!["x"], "kein Platz, aber eine Zeile");
    }

    #[test]
    fn cjk_bricht_ueberall_und_kinsoku_hoeflich() {
        let z = umbreche("漢字の続き", 3.0, |_| 1.0);
        assert_eq!(z, vec!["漢字の", "続き"]);
        // 。 will nicht an den Zeilenanfang: es folgt dem Wort.
        let z = umbreche("漢字。次", 2.0, |_| 1.0);
        assert_eq!(z, vec!["漢", "字。", "次"]);
        // （ darf nicht am Zeilenende einsam stehen.
        let z = umbreche("（あいう", 2.0, |_| 1.0);
        assert_eq!(z, vec!["（あ", "いう"]);
        // Gemischt: Lateinisches bleibt heil, am Han ist Gelenkstelle.
        let z = umbreche("ok漢字", 3.0, |_| 1.0);
        assert_eq!(z, vec!["ok漢", "字"]);
    }

    #[test]
    fn harte_umbrueche_leere_zeilen_und_leerraum_enden() {
        let z = umbreche("a\n\nb", 10.0, immer);
        assert_eq!(z, vec!["a", "", "b"]);
        // Aufgebrauchter Zeilenleerraum verrinnt nicht mit.
        let z = umbreche("ab cd ef", 3.0, |_| 1.0);
        assert_eq!(z, vec!["ab", "cd", "ef"]);
        assert_eq!(umbreche("", 9.0, immer), vec![""]);
        let z = umbreche("ein text", 1.0, |_| 4.0);
        assert_eq!(
            z.concat(),
            "eintext",
            "Hartschnitt zerteilt, verliert nichts"
        );
    }
}
