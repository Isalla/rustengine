//! Minimaler JSON-Leser für die flachen Körper der Rahmen-Ebene
//! (docs/netcode.md §5/§6): `welcome` und `hello` sind kleine, flache
//! Objekte — ein eigener Scanner hält den Crate frei von
//! Fremd-Crates (ADR-0006). Er findet `"schlüssel"` und liest den
//! Wert dahinter; verschachtelte Glechnamen sind im Vertrag nicht
//! vorgesehen und werden nicht unterstützt.

use std::borrow::Cow;

/// Zahl hinter `"key":` — akzeptiert Ganzzahl-, Komma- und
/// Exponent-Schreibweise (Go schreibt Fließkommas mit `e`).
pub fn number(body: &[u8], key: &str) -> Option<f64> {
    let at = value_start(body, key)?;
    let mut end = at;
    while end < body.len() && is_num_byte(body[end]) {
        end += 1;
    }
    std::str::from_utf8(&body[at..end])
        .ok()?
        .parse::<f64>()
        .ok()
}

/// Bool hinter `"key":`.
pub fn boolean(body: &[u8], key: &str) -> Option<bool> {
    let at = value_start(body, key)?;
    if body[at..].starts_with(b"true") {
        Some(true)
    } else if body[at..].starts_with(b"false") {
        Some(false)
    } else {
        None
    }
}

/// Ganzzahl-Liste hinter `"key":[…]` — für Erwartungs-Vektoren im
/// Interest-Golden. Leere Listen sind erlaubt (dann `Some(vec![])`).
pub fn uint_list(body: &[u8], key: &str) -> Option<Vec<u64>> {
    let at = value_start(body, key)?;
    if body[at] != b'[' {
        return None;
    }
    let mut out = Vec::new();
    let mut i = at + 1;
    loop {
        while i < body.len() && matches!(body[i], b' ' | b',' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if i >= body.len() {
            return None;
        }
        if body[i] == b']' {
            return Some(out);
        }
        let start = i;
        while i < body.len() && is_num_byte(body[i]) {
            i += 1;
        }
        out.push(
            std::str::from_utf8(&body[start..i])
                .ok()?
                .parse::<u64>()
                .ok()?,
        );
    }
}

/// Drei Zahlen als Array hinter `"key":` — die Positionsvektoren.
pub fn vec3(body: &[u8], key: &str) -> Option<[f64; 3]> {
    let at = value_start(body, key)?;
    if body[at] != b'[' {
        return None;
    }
    let mut out = [0.0f64; 3];
    let mut i = at + 1;
    for slot in out.iter_mut() {
        while i < body.len() && matches!(body[i], b' ' | b',' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        let start = i;
        while i < body.len() && is_num_byte(body[i]) {
            i += 1;
        }
        *slot = std::str::from_utf8(&body[start..i])
            .ok()?
            .parse::<f64>()
            .ok()?;
    }
    Some(out)
}

/// Die Objekt-Teile hinter `"key":[{…},{…}]` — für die Tabellen des
/// Interest-Golden. Leere Listen liefern ein leeres Vektor.
pub fn object_list<'a>(body: &'a [u8], key: &str) -> Option<Vec<&'a [u8]>> {
    let at = value_start(body, key)?;
    if body[at] != b'[' {
        return None;
    }
    let mut out = Vec::new();
    let mut i = at + 1;
    loop {
        while i < body.len() && matches!(body[i], b' ' | b',' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if i >= body.len() {
            return None;
        }
        if body[i] == b']' {
            return Some(out);
        }
        // Teilobjekt ab i bis zum balancierenden '}':
        let start = i;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        while i < body.len() {
            let b = body[i];
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
            } else if b == b'"' {
                in_string = true;
            } else if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            i += 1;
        }
        if i >= body.len() || depth != 0 {
            return None;
        }
        out.push(&body[start..i + 1]);
        i += 1;
    }
}

/// U64-Feld oder `None`, wenn der Schlüssel fehlt.
pub fn uint(body: &[u8], key: &str) -> Option<u64> {
    number(body, key).map(|v| v.max(0.0) as u64)
}

/// Der Text hinter `"key":"…"` als Byte-Schnitt, mit gelösten
/// Grund-Escape-Sequenzen (`\"`, `\\`, `\/`, `\n`, `\t`, `\r`).
/// Fremde Escapes und abgebrochene Strings sind `None` — der Leser
/// rät nie, er bricht ab.
pub fn string<'a>(body: &'a [u8], key: &str) -> Option<Cow<'a, [u8]>> {
    let at = value_start(body, key)?;
    if body[at] != b'"' {
        return None;
    }
    let mut out: Vec<u8> = Vec::new();
    let mut plain_start = at + 1;
    let mut i = at + 1;
    while i < body.len() {
        match body[i] {
            b'"' => {
                out.extend_from_slice(&body[plain_start..i]);
                return Some(Cow::Owned(out));
            }
            b'\\' => {
                out.extend_from_slice(&body[plain_start..i]);
                let next = *body.get(i + 1)?;
                let decoded = match next {
                    b'"' => b'"',
                    b'\\' => b'\\',
                    b'/' => b'/',
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    _ => return None,
                };
                out.push(decoded);
                i += 2;
                plain_start = i;
            }
            _ => i += 1,
        }
    }
    None
}

/// Das Teil-Objekt hinter `"key":{…}` — inklusive schließender Klammer
/// nicht verschachtelt gezählt, String-Rümpfe ignoriert. So bleiben
/// `observer`- und `entity`-Felder sauber getrennt, auch wenn beide ein
/// `team` tragen.
pub fn object<'a>(body: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let start = value_start(body, key)?;
    if body[start] != b'{' {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (i, &b) in body[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&body[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Anfang des Werts hinter `"key":` — Überschriften-Byte-Zeiger.
fn value_start(body: &[u8], key: &str) -> Option<usize> {
    let pattern = format!("\"{key}\"");
    let hay = std::str::from_utf8(body).ok()?;
    let mut from = 0;
    loop {
        let hit = hay.get(from..)?.find(pattern.as_str())?;
        let mut i = from + hit + pattern.len();
        // Leerzeichen, dann zwingend der Doppelpunkt.
        while i < body.len() && matches!(body[i], b' ' | b'\t') {
            i += 1;
        }
        if i < body.len() && body[i] == b':' {
            i += 1;
            while i < body.len() && matches!(body[i], b' ' | b'\t') {
                i += 1;
            }
            if i < body.len() {
                return Some(i);
            }
            return None;
        }
        from = from + hit + 1;
    }
}

fn is_num_byte(b: u8) -> bool {
    b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flache_felder_wie_go_marshal() {
        // Go's json.Marshal sortiert Schlüssel alphabetisch, ohne
        // Leerzeichen — genau so sieht der Draht aus.
        let welcome = br#"{"session":3,"tick_ms":50}"#;
        assert_eq!(uint(welcome, "session"), Some(3));
        assert_eq!(uint(welcome, "tick_ms"), Some(50));
        assert_eq!(uint(welcome, "feHLT"), None);
    }

    #[test]
    fn verschachtelte_und_kommas() {
        let hello = br#"{"entity":{"kind":7,"layer":1},"observer":{"layers":3,"max":20,"pos":[1.5,-2,3.25],"range":100,"team":4,"team_vision":true}}"#;
        assert_eq!(uint(hello, "layers"), Some(3));
        assert_eq!(uint(hello, "max"), Some(20));
        assert_eq!(boolean(hello, "team_vision"), Some(true));
        assert_eq!(vec3(hello, "pos"), Some([1.5, -2.0, 3.25]));
        assert_eq!(number(hello, "range"), Some(100.0));
        // Schlüssel zweiter Ebene sind einfach auffindbar (flach).
        assert_eq!(uint(hello, "kind"), Some(7));
    }

    #[test]
    fn objekt_sonder_isolierte_teamfarben() {
        // observer.team und entity.team dürfen sich nicht in die Eier
        // kommen: das Teil-Objekt kapselt die Feldersicht.
        let hello = br#"{"entity":{"kind":9,"layer":1,"team":2},"observer":{"layers":3,"pos":[0,0,0],"range":10,"team":7,"team_vision":false}}"#;
        let obs = object(hello, "observer").expect("observer-objekt");
        let ent = object(hello, "entity").expect("entity-objekt");
        assert_eq!(uint(obs, "team"), Some(7));
        assert_eq!(uint(ent, "team"), Some(2));
        assert_eq!(uint(obs, "kind"), None, "kind lebt nur in entity");
        // Klammern in Strings irritieren den Zähler nicht.
        let tricky =
            br#"{"observer":{"layers":3,"note":"{not} {an {object}","pos":[0,0,0],"range":10}}"#;
        assert!(object(tricky, "observer").is_some());
    }

    #[test]
    fn exponent_und_gleitkomma() {
        let b = br#"{"a":1e2,"b":-0.5,"c":0}"#;
        assert_eq!(number(b, "a"), Some(100.0));
        assert_eq!(number(b, "b"), Some(-0.5));
        assert_eq!(number(b, "c"), Some(0.0));
    }

    #[test]
    fn text_felder_escapes_und_aborne() {
        let b = br#"{"op":"lobby_join","player":"ada \"die\" x","secret":"a\\b\n"}"#;
        assert_eq!(string(b, "op").as_deref(), Some(&b"lobby_join"[..]));
        assert_eq!(
            string(b, "player").as_deref(),
            Some(&b"ada \"die\" x"[..]),
            "Anfuehrungszeichen bleiben Text"
        );
        assert_eq!(string(b, "secret").as_deref(), Some(&b"a\\b\n"[..]));
        assert_eq!(string(b, "feHLT"), None);
        // Fremder Escape und abgebrochener String: abbrechen, nicht raten.
        assert_eq!(string(br#"{"a":"x\qy"}"#, "a"), None);
        assert_eq!(string(br#"{"a":"brucht"#, "a"), None);
        // Ein Value, der kein String ist: auch abbrechen.
        assert_eq!(string(br#"{"a":7}"#, "a"), None);
    }
}
