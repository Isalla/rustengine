//! Ross-Export, Executable-Seite: `.rex` (Ross executable, §17).
//!
//! Ross' Zielbild definiert `.rex` als **ELF64 + Signatur** — immer
//! 64-Bit (Ross hat keinen 32-Bit-Loader), und die Endung ist reine
//! Anzeige, nie Vertrauensanker (§17: Launchrecht gibt nur Signatur +
//! Hash nach §15 plus Erststart-Consent). Auf der Ross-Seite gibt es
//! dafür noch keinen Lader-Code — dieses Modul ist darum die
//! Hersteller-Seite der Engine mit zwei festen Stücken:
//!
//! 1. **Der ELF64-Prüfer** ([`elf64_pruefen`]) gilt exakt den Regeln
//!    des Zielbilds: Magie, Klasse 2, little-endian, Version 1,
//!    ET_EXEC oder ET_DYN, Maschine x86_64. Ein Bild, das Ross nicht
//!    laden würde, verlässt den Export nicht.
//! 2. **Der Signatursatz als Schweif** ([`signiere`]) — weil Ross die
//!    Anheftung noch nicht eingefroren hat, spiegelt er die
//!    Konvention des RPP1-Containers: dieselben Kappen, derselbe
//!    Bereichsgedanke (signiert wird alles vor dem Satz), und er sitzt
//!    hinter allem, wo jeder Lader ihn vorfindet, ohne das ELF zu
//!    stören. Der Satz ist rückwärts lesbar und verlustfrei
//!    abtrennbar ([`untersuchen`]) — der ELF vor dem Satz trägt den
//!    Digest.
//!
//! ```text
//! rex = elf | sig | key_id | key_id_len u16 | sig_len u32 | "REX1"
//! ```
//!
//! Die Krypto-Haken sind dieselbe Trait-Familie wie im
//! [`crate::ross`]-Container (Sha256/DevSigner als Platzhalter bis zur
//! Ross-Krypto-Freigabe) — wer den Produktions-Backend einhängt,
//! hängt ihn einmal ein, für beide Formate.
//!
//! Freeze-ehrlich: Das `REX1`-Schema ist ein dokumentierter
//! Engine-Vorschlag, kein Ross-Standard. Sobald Ross seinen Lader
//! einfriert, wird dieses Modul auf sein Schema umgestellt — Trait
//! und Prüflogik bleiben, nur der Schweif tauscht die Kleider.

use anyhow::{bail, Result};

use crate::ross::{Digester, SignatureVerifier, Signer};

/// Magie des Signatursatzens (Ende der Datei).
pub const MAGIC: &[u8; 4] = b"REX1";

/// Kappen in Ross-Manier: Signatur höchstens 4 KiB (wie der
/// RPP1-Signatursatz), Schlüsselkennung 1..=65 535 Byte, nie leer.
const MAX_SIG: usize = 4096;

/// Feste Felder am Ende: Magie + sig_len + key_id_len.
const ANHANG: usize = 4 + 4 + 2;

// ---------- Der ELF64-Prüfer ----------

/// Was ein geprüfter ELF-Kopf meldet: Dateityp und Maschine (Knackpunkt
/// für die `.rex`-Regeln).
#[derive(Debug, PartialEq, Eq)]
pub struct RexInfo {
    /// "ET_EXEC" oder "ET_DYN" (PIE) — die einzigen Startformen von Ross.
    pub typ: &'static str,
    /// "x86_64" — Ross M1 hat nur dieses Ziel.
    pub maschine: &'static str,
}

/// Prüft den ELF-Kopf gegen Ross' Start-Regeln (§17: ELF64, klein,
/// 64-Bit-Loader nur für x86_64). Nicht geprüft — und redlich so:
/// Segment-Inhalte; der Lader prüft zur Laufzeit, wir halten nur das
/// Bild für unzulässig, das Ross wegen seiner Form nie starten würde.
pub fn elf64_pruefen(buf: &[u8]) -> Result<RexInfo> {
    if buf.len() < 64 {
        bail!("rex: zu kurz für einen ELF64-Kopf ({} Byte)", buf.len());
    }
    if &buf[0..4] != b"\x7fELF" {
        bail!("rex: keine ELF-Magie");
    }
    if buf[4] != 2 {
        bail!(
            "rex: ELF{} — Ross hat keinen 32-Bit-Loader, .rex ist immer 64-Bit",
            if buf[4] == 1 { 32 } else { buf[4] }
        );
    }
    if buf[5] != 1 {
        bail!("rex: ELF-Datenordnung {} — Ross lädt little-endian", buf[5]);
    }
    if buf[6] != 1 {
        bail!("rex: ELF-Version {} — es gilt EV_VERSION 1", buf[6]);
    }
    let typ = u16::from_le_bytes([buf[16], buf[17]]);
    let maschine = u16::from_le_bytes([buf[18], buf[19]]);
    let typ = match typ {
        2 => "ET_EXEC",
        3 => "ET_DYN",
        1 => bail!("rex: ET_REL (Objektdatei) — eine .rex ist eine gebundene, startbare Datei"),
        4 => bail!("rex: ET_CORE — ein Kernspeicher-Abzug ist keine Last"),
        _ => bail!("rex: Dateityp {typ} unbekannt"),
    };
    if maschine != 0x3E {
        bail!(
            "rex: Maschine 0x{maschine:X} — Ross M1 startet nur x86_64 (0x3E); \
             andere Ziele brauchen einen Ross-Lader"
        );
    }
    // Programmtabelle wenigstens der Größe nach am Platz lassen: wer
    // Einträge ankündigt, die aus dem Bild ragen, ist kein Bild.
    let phoff = u64::from_le_bytes(buf[32..40].try_into().unwrap()) as usize;
    let phentsize = u16::from_le_bytes([buf[54], buf[55]]) as usize;
    let phnum = u16::from_le_bytes([buf[56], buf[57]]) as usize;
    if phnum > 0 {
        let ende = phoff
            .checked_add(
                phentsize
                    .checked_mul(phnum)
                    .ok_or_else(|| anyhow::anyhow!("rex: Programmtabelle läuft über"))?,
            )
            .ok_or_else(|| anyhow::anyhow!("rex: Programmtabelle läuft über"))?;
        if ende > buf.len() {
            bail!("rex: Programmtabelle ragt aus dem Bild");
        }
    }
    Ok(RexInfo {
        typ,
        maschine: "x86_64",
    })
}

// ---------- Der Signatursatz ----------

/// Ein gelesenes `.rex`: der reine ELF (ohne Satz) und seine
/// Signaturfelder — alle als Scheiben in denselben Bytes.
#[derive(Debug)]
pub struct Rex<'a> {
    pub elf: &'a [u8],
    pub key_id: &'a [u8],
    pub sig: &'a [u8],
}

/// Hängt den Signatursatz an ein geprüftes ELF64-Bild. Der Digest gilt
/// dem ELF allein — alles vor dem Satz, Spiegel zu RPP1.
pub fn signiere(elf: &[u8], digester: &dyn Digester, signer: &dyn Signer) -> Result<Vec<u8>> {
    elf64_pruefen(elf)?;
    let digest = digester.digest(elf);
    let sig = signer.sign(&digest);
    let id = signer.key_id();
    if id.is_empty() || id.len() > u16::MAX as usize {
        bail!("rex: Schlüsselkennung unzulässig ({} Byte)", id.len());
    }
    if sig.is_empty() || sig.len() > MAX_SIG {
        bail!("rex: Signatur unzulässig ({} Byte)", sig.len());
    }
    let mut out = Vec::with_capacity(elf.len() + ANHANG + sig.len() + id.len());
    out.extend_from_slice(elf);
    out.extend_from_slice(&sig);
    out.extend_from_slice(&id);
    out.extend_from_slice(&(id.len() as u16).to_le_bytes());
    out.extend_from_slice(&(sig.len() as u32).to_le_bytes());
    out.extend_from_slice(MAGIC);
    Ok(out)
}

/// Liest den Satz rückwärts und prüft dabei den ELF — ein Bild, das
/// Ross nicht starten würde, hat auch keine Signatur verdient.
pub fn untersuchen(buf: &[u8]) -> Result<Rex<'_>> {
    if buf.len() < ANHANG + 1 || &buf[buf.len() - 4..] != MAGIC {
        bail!("rex: kein Signatursatz (REX1) am Dateiende");
    }
    let at = buf.len() - ANHANG;
    let sig_len = u32::from_le_bytes(buf[at + 2..at + 6].try_into().unwrap()) as usize;
    let id_len = u16::from_le_bytes(buf[at..at + 2].try_into().unwrap()) as usize;
    if sig_len == 0 || sig_len > MAX_SIG {
        bail!("rex: Signaturlänge {sig_len} unzulässig");
    }
    if id_len == 0 {
        bail!("rex: leere Schlüsselkennung");
    }
    let satz = ANHANG
        .checked_add(sig_len)
        .and_then(|s| s.checked_add(id_len))
        .ok_or_else(|| anyhow::anyhow!("rex: Signatursatz läuft über"))?;
    let Some(elf_ende) = buf.len().checked_sub(satz) else {
        bail!("rex: Signatursatz größer als die Datei");
    };
    let sig = &buf[elf_ende..elf_ende + sig_len];
    let key_id = &buf[elf_ende + sig_len..elf_ende + sig_len + id_len];
    let elf = &buf[..elf_ende];
    elf64_pruefen(elf)?;
    Ok(Rex { elf, key_id, sig })
}

/// Der reine ELF ohne den Satz — für jedweden Vergleich mit dem
/// Auslieferungsbild vor der Signatur.
pub fn ohne_sig(buf: &[u8]) -> Result<&[u8]> {
    Ok(untersuchen(buf)?.elf)
}

/// Hat die Datei einen Satz? (Für die Unterscheidung „offen" und
/// „fremd" im Arztbericht — [`untersuchen`] prüft der tiefer.)
pub fn hat_sig(buf: &[u8]) -> bool {
    buf.len() > ANHANG && buf.ends_with(MAGIC)
}

/// Signatur prüfen (Digest über den ELF, Verifier fragen) und die
/// Kopf-Infos melden. Reihenfolge wie bei Ross: erst die Signatur,
/// dann darf jemand den Inhalt auswerten.
pub fn pruefe_signatur(
    buf: &[u8],
    verifier: &dyn SignatureVerifier,
    digester: &dyn Digester,
) -> Result<RexInfo> {
    let rex = untersuchen(buf)?;
    let d = digester.digest(rex.elf);
    if !verifier.verify(rex.key_id, &d, rex.sig) {
        bail!("rex: Signatur verworfen");
    }
    elf64_pruefen(rex.elf)
}
