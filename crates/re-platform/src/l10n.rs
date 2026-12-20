//! Übersetzungs-Tabellen (M21-8): Kataloge, Ketten, Mehrzahlen.
//!
//! Starter-Inhalte sollen sprechbar ausgeliefert werden. Diese Naht
//! ist reine Schreibstube: kein Dateizugriff, keine Uhr, kein Display
//! — Spiele lesen den JSON-Text selbst ein (Datei, eingebettet,
//! Netzwerk) und füttern ihn durch [`Katalog::aus_json`]. Die
//! eigentliche Schriftsetzung (RTL-Umordnung, Zeilenumbruch) lebt bei
//! den Layout-Werkzeugen in `re_render::ui::script`.
//!
//! ## Format
//!
//! ```json
//! {
//!   "locale": "de",
//!   "messages": {
//!     "menu.play": "Spielen",
//!     "apples": { "one": "{n} Apfel", "other": "{n} Äpfel" }
//!   }
//! }
//! ```
//!
//! Werte sind entweder schlichte Texte oder Objekte mit den
//! CLDR-Kategorien `zero`/`one`/`two`/`few`/`many`/`other`. Eine
//! fehlende Kategorie fällt auf `other`, ein fehlender Text die
//! Sprache herunter (Region → Basis → Standard) und am Ende auf den
//! Schlüssel selbst — eine Anfrage panikt nie. In Texten stehen
//! `{platzhalter}`, die [`tekst`](Tabelle::tekst) aus Argumenten
//! füllt; `{{` und `}}` sind_escape.

use std::collections::BTreeMap;

use crate::options::{json_lesen, JValue};

/// Schreibrichtung einer Sprache (Basis-Tag, grob aber ehrlich).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Richtung {
    Ltr,
    Rtl,
}

/// Rechts-nach-links-Schriften (Basis-Tags nach ISO 639).
const RTL: &[&str] = &[
    "ar", "he", "fa", "ur", "yi", "dv", "ku", "ps", "sd", "ug", "ckb",
];

/// Die Sprachfamilie der Mehrzahl-Regel (CLDR, Ganzzahl-Näherung).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Regel {
    /// one bei 1, sonst other (germanisch, romanisch außer fr/pt, …)
    Eine,
    /// one bei 0 und 1 (französisch, portugiesisch, persisch, bengalisch)
    NullOderEine,
    /// tschechisch/slowakisch: one bei 1, few bei 2..=4, sonst other
    VierBis,
    /// slawisch: one/few/many/other über 10er- und 100er-Reste
    Slawisch,
    /// arabisch: zero/one/two/few/many/other über den 100er-Rest
    Arabisch,
    /// nur other (ostasiatisch und Verwandte)
    NurAndere,
}

/// CLDR-Mehrzahlkategorien (Ganzzahlen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mehrzahl {
    Null,
    Eins,
    Zwei,
    Wenige,
    Viele,
    Andere,
}

impl Mehrzahl {
    /// Name wie im JSON (`"few"` …).
    pub fn name(&self) -> &'static str {
        match self {
            Mehrzahl::Null => "zero",
            Mehrzahl::Eins => "one",
            Mehrzahl::Zwei => "two",
            Mehrzahl::Wenige => "few",
            Mehrzahl::Viele => "many",
            Mehrzahl::Andere => "other",
        }
    }

    fn aus_name(s: &str) -> Option<Self> {
        Some(match s {
            "zero" => Mehrzahl::Null,
            "one" => Mehrzahl::Eins,
            "two" => Mehrzahl::Zwei,
            "few" => Mehrzahl::Wenige,
            "many" => Mehrzahl::Viele,
            "other" => Mehrzahl::Andere,
            _ => return None,
        })
    }

    /// Kategorie einer Menge nach der Regel der Sprache.
    pub fn kategorie(sprache: &str, n: u64) -> Self {
        match regel(sprache) {
            Regel::Eine => {
                if n == 1 {
                    Mehrzahl::Eins
                } else {
                    Mehrzahl::Andere
                }
            }
            Regel::NullOderEine => {
                if n == 0 || n == 1 {
                    Mehrzahl::Eins
                } else {
                    Mehrzahl::Andere
                }
            }
            Regel::VierBis => match n {
                1 => Mehrzahl::Eins,
                2..=4 => Mehrzahl::Wenige,
                _ => Mehrzahl::Andere,
            },
            Regel::Slawisch => {
                let (m100, m10) = (n % 100, n % 10);
                if m10 == 1 && m100 != 11 {
                    Mehrzahl::Eins
                } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                    Mehrzahl::Wenige
                } else if m10 == 0 || (5..=9).contains(&m10) || (11..=14).contains(&m100) {
                    Mehrzahl::Viele
                } else {
                    Mehrzahl::Andere
                }
            }
            Regel::Arabisch => {
                if n == 0 {
                    Mehrzahl::Null
                } else {
                    match n % 100 {
                        1 => Mehrzahl::Eins,
                        2 => Mehrzahl::Zwei,
                        3..=10 => Mehrzahl::Wenige,
                        11..=99 => Mehrzahl::Viele,
                        _ => Mehrzahl::Andere,
                    }
                }
            }
            Regel::NurAndere => Mehrzahl::Andere,
        }
    }
}

/// Regel einer Sprache nach Basis-Tag (Stück vor dem ersten `-`).
fn regel(sprache: &str) -> Regel {
    match basis(sprache).as_str() {
        "fr" | "pt" | "fa" | "bn" => Regel::NullOderEine,
        "cs" | "sk" => Regel::VierBis,
        "ru" | "uk" | "be" | "pl" | "sr" | "hr" | "bs" => Regel::Slawisch,
        "ar" => Regel::Arabisch,
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "jv" | "su" | "lo" | "my" | "km" => {
            Regel::NurAndere
        }
        // Deutsch, Englisch, Niederländisch, Skandinavisch, Italienisch,
        // Spanisch, Griechisch, Türkisch, Finnisch, Unbekanntes: die
        // germanische Kurzform ist die harmloseste Vorgabe.
        _ => Regel::Eine,
    }
}

/// Basis-Tag: Kleinbuchstaben, Region abgeschnitten.
fn basis(tag: &str) -> String {
    tag.split('-').next().unwrap_or("").to_ascii_lowercase()
}

/// Schreibrichtung der Sprache zum Basis-Tag.
pub fn richtung(tag: &str) -> Richtung {
    if RTL.contains(&basis(tag).as_str()) {
        Richtung::Rtl
    } else {
        Richtung::Ltr
    }
}

/// Ein Text: entweder schlicht oder nach Mehrzahl aufgesplittert.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Eintrag {
    schlicht: Option<String>,
    formen: BTreeMap<Mehrzahl, String>,
}

impl Eintrag {
    /// Form mit doppeltem Rückfall: fehlende Kategorie ⇒ `other`,
    /// gar keine Formen ⇒ der schlichte Text.
    fn text(&self, k: Option<Mehrzahl>) -> Option<&str> {
        let fund = k
            .and_then(|k| self.formen.get(&k))
            .or_else(|| self.formen.get(&Mehrzahl::Andere))
            .or(self.schlicht.as_ref())?;
        Some(fund.as_str())
    }
}

/// Ein Sprach-Katalog: seine Sprache plus ihre Texte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Katalog {
    sprache: String,
    texte: BTreeMap<String, Eintrag>,
}

impl Katalog {
    /// Strenger Leser: Wurzel muss ein Objekt mit `locale` (Text) und
    /// `messages` (Objekt aus Texten/Form-Objekten) sein; Unbekanntes
    /// sagt ehrlich ab — wie die engine.json des Editors.
    pub fn aus_json(text: &str) -> Result<Self, String> {
        let JValue::Objekt(felder) = json_lesen(text)? else {
            return Err("Wurzel ist kein Objekt".into());
        };
        let mut sprache = None;
        let mut texte = BTreeMap::new();
        for (schluessel, wert) in felder {
            match schluessel.as_str() {
                "locale" => match wert {
                    JValue::Text(t) if !t.is_empty() => sprache = Some(t),
                    _ => return Err("locale: nicht-leerer Text erwartet".into()),
                },
                "messages" => {
                    let JValue::Objekt(m) = wert else {
                        return Err("messages: Objekt erwartet".into());
                    };
                    for (k, v) in m {
                        texte.insert(k, eintrag_aus(&v)?);
                    }
                }
                other => return Err(format!("unbekanntes Feld {other:?}")),
            }
        }
        Ok(Self {
            sprache: sprache.ok_or("locale fehlt")?,
            texte,
        })
    }

    pub fn sprache(&self) -> &str {
        &self.sprache
    }

    pub fn anzahl(&self) -> usize {
        self.texte.len()
    }

    /// Alle Codepunkte dieses Katalogs, sortiert und eindeutig — der
    /// Futter-Trog fürs `FontAtlas::build`: Setzung braucht die
    /// Glyphen, bevor sie welche zeigen kann.
    pub fn zeichen_vorrat(&self) -> String {
        let mut punkte: Vec<char> = self
            .texte
            .values()
            .flat_map(|e| e.schlicht.iter().chain(e.formen.values()))
            .flat_map(|s| s.chars().filter(|c| !c.is_whitespace()))
            .collect();
        punkte.sort_unstable();
        punkte.dedup();
        punkte.into_iter().collect()
    }

    fn schlüssel(&self) -> impl Iterator<Item = &str> {
        self.texte.keys().map(String::as_str)
    }
}

fn eintrag_aus(wert: &JValue) -> Result<Eintrag, String> {
    match wert {
        JValue::Text(t) => Ok(Eintrag {
            schlicht: Some(t.clone()),
            formen: BTreeMap::new(),
        }),
        JValue::Objekt(formen) => {
            let mut aus = Eintrag::default();
            for (k, v) in formen {
                let JValue::Text(t) = v else {
                    return Err(format!("Form {k:?}: Text erwartet"));
                };
                let kategorie =
                    Mehrzahl::aus_name(k).ok_or_else(|| format!("unbekannte Form {k:?}"))?;
                if aus.formen.insert(kategorie, t.clone()).is_some() {
                    return Err(format!("Doppelform {k:?}"));
                }
            }
            if aus.formen.is_empty() {
                return Err("Form-Objekt ohne Kategorien".into());
            }
            Ok(aus)
        }
        _ => Err("Text oder Form-Objekt erwartet".into()),
    }
}

/// Die Spieltafel: Kataloge, aktive Kette, Anfrage mit Rückfall.
#[derive(Debug, Clone)]
pub struct Tabelle {
    standard: String,
    kataloge: BTreeMap<String, Katalog>,
    kette: Vec<String>,
}

impl Tabelle {
    /// Neue Tafel; `standard` ist die Sprache, die immer zuletzt fragt.
    pub fn neu(standard: &str) -> Self {
        let standard = standard.to_ascii_lowercase();
        Self {
            kette: vec![standard.clone()],
            standard,
            kataloge: BTreeMap::new(),
        }
    }

    /// Katalog aufnehmen (gleiche Sprache wird ersetzt).
    pub fn lege_an(&mut self, katalog: Katalog) {
        self.kataloge
            .insert(katalog.sprache.to_ascii_lowercase(), katalog);
    }

    /// Aktive Sprache setzen; die Kette wird `ganzes Tag → Basis → Standard`.
    pub fn setze_sprache(&mut self, tag: &str) {
        let tag = tag.to_ascii_lowercase();
        let mut kette = vec![tag.clone()];
        if let Some((b, _)) = tag.split_once('-') {
            if b != tag {
                kette.push(b.to_string());
            }
        }
        if !kette.contains(&self.standard) {
            kette.push(self.standard.clone());
        }
        self.kette = kette;
    }

    pub fn sprache(&self) -> &str {
        &self.kette[0]
    }

    /// Schreibrichtung der aktiven Sprache.
    pub fn richtung(&self) -> Richtung {
        richtung(self.sprache())
    }

    /// Rohtext über die Kette; `k = None` meint schlicht/other.
    fn finden(&self, schluessel: &str, k: Option<Mehrzahl>) -> Option<(&str, &str)> {
        for sprache in &self.kette {
            if let Some(e) = self
                .kataloge
                .get(sprache)
                .and_then(|ka| ka.texte.get(schluessel))
                .and_then(|e| e.text(k))
            {
                return Some((sprache, e));
            }
        }
        None
    }

    /// Hat irgendein Katalog der Kette diesen Schlüssel?
    pub fn hat(&self, schluessel: &str) -> bool {
        self.finden(schluessel, None).is_some()
    }

    /// Nur-Form-Anfrage ohne Interpolation (Werkzeugseiten, Suche).
    pub fn schlicht(&self, schluessel: &str) -> Option<&str> {
        self.finden(schluessel, None).map(|(_, t)| t)
    }

    /// Text für eine Menge, mit Argumenten. Die Mehrzahl-Regel stammt
    /// von der Sprache, die den Fund tat; Fehlanzeige in der ganzen
    /// Kette antwortet der Schlüssel (Spielsprache: nie Panik, nie
    /// Leere).
    ///
    /// Zwei Platzhalter kommen von selbst: `n` und `0` tragen die
    /// Menge (Dezimal) — die CLDR-Gepflogenheit; `args` schlagen sie.
    pub fn tekst(&self, schluessel: &str, menge: u64, args: &[(&str, &str)]) -> String {
        let Some((sprache, _)) = self.finden(schluessel, None) else {
            return schluessel.to_string();
        };
        let k = Mehrzahl::kategorie(sprache, menge);
        let template = self
            .finden(schluessel, Some(k))
            .expect("Fund mit None trägt auch Fund mit Some");
        setze(template.1, menge, args)
    }

    /// Alle Schlüssel aller Kataloge, geordnet (Übersetzungs-Reports).
    pub fn schlüssel(&self) -> Vec<String> {
        let set: std::collections::BTreeSet<&str> =
            self.kataloge.values().flat_map(|k| k.schlüssel()).collect();
        set.into_iter().map(str::to_string).collect()
    }

    /// Fehlende Übersetzungen: Schlüssel der Bezugssprache, die der
    /// **eigene** Katalog der aktiven Sprache nicht hat — ohne den
    /// Rückfall auf den Standard, denn der übersetzt nichts, er
    /// schweigt nur in einer anderen Sprache (Lücken-Report).
    pub fn lücken(&self, bezug: &str) -> Vec<String> {
        let Some(bezug) = self.kataloge.get(&bezug.to_ascii_lowercase()) else {
            return Vec::new();
        };
        let aktiv = self.kataloge.get(&self.kette[0]);
        bezug
            .schlüssel()
            .filter(|k| {
                aktiv
                    .and_then(|a| a.texte.get(*k))
                    .and_then(|e| e.text(None))
                    .is_none()
            })
            .map(str::to_string)
            .collect()
    }
}

/// `{{`/`}}` sind_escape; `{name}` füllt aus `args` (erste Treffer
/// gewinnen), sonst aus den Eingangs-Spenden `n`/`0`; Unbekanntes
/// bleibt stehen, wie es war.
fn setze(template: &str, menge: u64, args: &[(&str, &str)]) -> String {
    let menge_text = menge.to_string();
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while !rest.is_empty() {
        match rest.as_bytes()[0] {
            b'{' if rest.as_bytes().get(1) == Some(&b'{') => {
                out.push('{');
                rest = &rest[2..];
            }
            b'}' if rest.as_bytes().get(1) == Some(&b'}') => {
                out.push('}');
                rest = &rest[2..];
            }
            b'{' => {
                let name_ende = rest[1..].find('}');
                match name_ende {
                    Some(ende) => {
                        let name = &rest[1..1 + ende];
                        let wert =
                            args.iter()
                                .find(|(k, _)| *k == name)
                                .map(|(_, v)| *v)
                                .or(match name {
                                    "n" | "0" => Some(menge_text.as_str()),
                                    _ => None,
                                });
                        match wert {
                            Some(v) => out.push_str(v),
                            None => {
                                out.push_str(&rest[..ende + 2]);
                            }
                        }
                        rest = &rest[ende + 2..];
                    }
                    None => {
                        out.push('{');
                        rest = &rest[1..];
                    }
                }
            }
            _ => {
                // Zeichen für Zeichen: nur { und } steuern; der Rest
                // (UTF-8 hin oder her) wandert unverändert.
                let c = rest.chars().next().expect("nicht leer");
                let l = c.len_utf8();
                out.push_str(&rest[..l]);
                rest = &rest[l..];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn katalog(sprache: &str, messages: &str) -> Result<Katalog, String> {
        Katalog::aus_json(&format!(
            "{{\"locale\":\"{sprache}\",\"messages\":{messages}}}"
        ))
    }

    #[test]
    fn strenger_leser_wehrt_kummer_formen_ab() {
        assert!(Katalog::aus_json("[]").is_err(), "Wurzel kein Objekt");
        assert!(Katalog::aus_json("{}").is_err(), "locale fehlt");
        assert!(katalog("de", "7").is_err(), "messages kein Objekt");
        assert!(katalog("", "{}").is_err(), "leere Sprache");
        assert!(katalog("de", r#"{"a":7}"#).is_err(), "Zahl als Text");
        assert!(
            katalog("de", r#"{"a":{"andere":"x"}}"#).is_err(),
            "falscher Formname"
        );
        assert!(katalog("de", r#"{"a":{}}"#).is_err(), "leeres Form-Objekt");
        assert!(
            katalog("de", r#"{"a":{"one":7}}"#).is_err(),
            "Form ohne Text"
        );
        assert!(
            katalog("de", r#"{"a":{"one":"x","many":"y"}}"#).is_ok(),
            "zwei Formen"
        );
        assert!(katalog("de", r#"{"a":[1]}"#).is_err(), "Liste als Text");
        let k = katalog("de", r#"{"a":"x","b":{"one":"y"}}"#).expect("gültig");
        assert_eq!((k.sprache(), k.anzahl()), ("de", 2));
    }

    #[test]
    fn kette_fallt_von_region_zur_basis_zum_standard() {
        let mut t = Tabelle::neu("en");
        t.lege_an(katalog("en", r#"{"guss":"pour","hallo":"hi"}"#).unwrap());
        t.lege_an(katalog("de", r#"{"guss":"Guss"}"#).unwrap());
        t.lege_an(katalog("de-at", r#"{"guss":"Guss (AT)"}"#).unwrap());
        t.setze_sprache("de-AT");
        assert_eq!(t.schlicht("guss"), Some("Guss (AT)"));
        t.setze_sprache("de-CH");
        assert_eq!(
            t.schlicht("guss"),
            Some("Guss"),
            "Region fehlt, Basis trifft"
        );
        assert_eq!(t.schlicht("hallo"), Some("hi"), "Lücke fällt auf Standard");
        assert_eq!(
            t.tekst("fehlend", 1, &[]),
            "fehlend",
            "Schlüssel ist der Notnagel"
        );
        assert!(t.hat("guss") && !t.hat("nix"));
        assert_eq!(t.sprache(), "de-ch");
    }

    #[test]
    fn mehrzahlen_treffen_die_sprachfamilien() {
        use Mehrzahl::*;
        assert_eq!(Mehrzahl::kategorie("en", 1), Eins);
        assert_eq!(Mehrzahl::kategorie("en", 2), Andere);
        assert_eq!(Mehrzahl::kategorie("fr", 0), Eins, "null ist eins");
        assert_eq!(Mehrzahl::kategorie("de-AT", 1), Eins, "Basis regiert");
        // Slawisch: 1 eins, 2-4 wenige, 5-20 viele, 21 wieder eins.
        for (n, k) in [
            (1, Eins),
            (2, Wenige),
            (5, Viele),
            (11, Viele),
            (21, Eins),
            (24, Wenige),
            (104, Wenige),
            (111, Viele),
        ] {
            assert_eq!(Mehrzahl::kategorie("ru", n), k, "ru {n}");
        }
        // Tschechisch: 1 / 2-4 / Rest.
        assert_eq!(Mehrzahl::kategorie("cs", 3), Wenige);
        assert_eq!(Mehrzahl::kategorie("cs", 5), Andere);
        // Arabisch: 0 zero, 1 one, 2 two, 3-10 few, 11-99 many, 100+ other.
        for (n, k) in [
            (0, Null),
            (1, Eins),
            (2, Zwei),
            (3, Wenige),
            (10, Wenige),
            (11, Viele),
            (99, Viele),
            (100, Andere),
            (101, Eins),
        ] {
            assert_eq!(Mehrzahl::kategorie("ar", n), k, "ar {n}");
        }
        // Ostasien kennt keinen Plural.
        assert_eq!(Mehrzahl::kategorie("ja", 3), Andere);
        assert_eq!(Mehrzahl::Wenige.name(), "few");
    }

    #[test]
    fn form_fallt_auf_other_und_andere_sprache() {
        let mut t = Tabelle::neu("en");
        t.lege_an(
            katalog(
                "de",
                r#"{"aepfel":{"one":"{n} Apfel","other":"{n} Äpfel"},
                     "birnen":{"one":"{n} Birne"},"kirsch":{"other":"{n} Kirsch"},"pflaum":"{n} Pflaum"}"#,
            )
            .unwrap(),
        );
        t.lege_an(katalog("en", r#"{"birnen":{"other":"{n} pears","two":"{n} pair"}}"#).unwrap());
        t.setze_sprache("de");
        assert_eq!(t.tekst("aepfel", 1, &[]), "1 Apfel");
        assert_eq!(t.tekst("aepfel", 7, &[]), "7 Äpfel");
        // one-Fund für 7: kein other in de, Kette reicht bis en —
        // aber en hat other … wait: de hat for 7 (Andere): one only.
        // Rückfall gilt zuerst Kategorie-los (de one exists), dann
        // mit Kategorie: de other fehlt, en two (n=7? no) en other.
        assert_eq!(
            t.tekst("birnen", 0, &[]),
            "0 pears",
            "de ohne other ⇒ en other"
        );
        assert_eq!(t.tekst("birnen", 1, &[]), "1 Birne", "de one trifft zuerst");
        assert_eq!(t.tekst("kirsch", 9, &[]), "9 Kirsch", "many-Fund ⇒ other");
        assert_eq!(
            t.tekst("pflaum", 9, &[]),
            "9 Pflaum",
            "schlicht ohne Formen"
        );
    }

    #[test]
    fn platzhalter_fuellen_escapes_ruhen() {
        assert_eq!(setze("{a} + {b}", 3, &[("a", "1"), ("b", "2")]), "1 + 2");
        assert_eq!(
            setze("{n} und {0}", 12, &[]),
            "12 und 12",
            "Eingangs-Spende"
        );
        assert_eq!(
            setze("{a}", 5, &[("x", "y")]),
            "{a}",
            "unbekannt bleibt stehen"
        );
        assert_eq!(setze("{{literal}}", 0, &[]), "{literal}", "Escape");
        assert_eq!(setze("offen {", 0, &[]), "offen {", "ohne Schluss");
        assert_eq!(
            setze("{a}", 0, &[("a", "zuerst"), ("a", "später")]),
            "zuerst",
            "erster Treffer zählt"
        );
        assert_eq!(
            setze("grüße {w}!", 0, &[("w", "äöü")]),
            "grüße äöü!",
            "UTF-8 heil"
        );
        assert_eq!(
            setze("{n}", 7, &[("n", "sieben")]),
            "sieben",
            "args schlagen Spende"
        );
    }

    #[test]
    fn richtung_kennt_die_rechtsläufer() {
        assert_eq!(richtung("ar"), Richtung::Rtl);
        assert_eq!(richtung("he-IL"), Richtung::Rtl);
        assert_eq!(richtung("de"), Richtung::Ltr);
        assert_eq!(richtung("ja"), Richtung::Ltr);
        let mut t = Tabelle::neu("en");
        t.setze_sprache("ar-EG");
        assert_eq!(t.richtung(), Richtung::Rtl);
    }

    #[test]
    fn zeichenvorrat_sortiert_ohne_leerraum() {
        let k = katalog("de", r#"{"a":"äÖ ü!","b":{"one":"ü?"}}"#).unwrap();
        let v: Vec<char> = k.zeichen_vorrat().chars().collect();
        let mut sortiert = v.clone();
        sortiert.sort_unstable();
        sortiert.dedup();
        assert_eq!(v, sortiert, "geordnet und ohne Duplikate");
        assert!(v.contains(&'ä') && v.contains(&'Ö') && v.contains(&'!'));
        assert!(!v.contains(&' '), "Leerzeichen sind keine Glyphen-Sorge");
    }

    #[test]
    fn lücken_report_zeigt_was_feht() {
        let mut t = Tabelle::neu("en");
        t.lege_an(katalog("en", r#"{"a":"A","b":"B","c":"C"}"#).unwrap());
        t.lege_an(katalog("de", r#"{"b":"B"}"#).unwrap());
        t.setze_sprache("de");
        let mut fehlen = t.lücken("en");
        fehlen.sort();
        assert_eq!(fehlen, vec!["a".to_string(), "c".to_string()]);
        t.setze_sprache("en");
        assert!(t.lücken("en").is_empty(), "die Quelle ist niemals leer");
        assert!(t.lücken("xx").is_empty(), "unbekannte Bezugssprache: still");
        assert_eq!(t.schlüssel().len(), 3, "vereinigte Schlüssel");
    }
}
