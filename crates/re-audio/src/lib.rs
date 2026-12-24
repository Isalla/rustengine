//! `re-audio` — der Rust-Runtime-Mixer der Engine (M8).
//!
//! Heimstätte des SFX-Event-Systems (Plan: `docs/rendering.md` §6):
//! Busse, Sidechaining, Hall, 3D-Räumlichkeit, Sample-Wiedergabe.
//! Box A liefert den dependency-freien DSP-Kern — der Mixer ist
//! reine Rust-Arithmetik und läuft headless (Pi, CI): ein Frame ist
//! ein Block Stereopaare, der Kernel schreibt ihn in einen
//! Caller-Puffer. Box B dockt die Geräteausgabe über cpal an
//! (Feature `device`) und die SFX-Events obendrauf; der stumme
//! Pfad (`backend::Silent`) bleibt immer verfügbar — er validiert
//! nur Graphen und zählt Frames, wie es der Plan für
//! Headless/CI-Tore vorsieht. Sound Box A gibt dem Mixer
//! räumliche Ausgänge: `Mixer::layout` wählt Stereo (Default),
//! binaurales Kopfhörer-Panning, das 5.1-Bett (VBAP) oder 2D-FOA —
//! die Gesetze wohnen in `out`, der Gerätepfad bleibt zweikanalig.
//! Sound Box C öffnet die Nahtstelle zur immersiven/proprietären
//! Ausgabe: Objekt-Zapfhahn, das offene REOF-Objektstrom-Format und
//! die fähigkeitsgesteuerte EAX-Weiche wohnen in `immersive`; die
//! eigentlichen Atmos/DTS:X-Encoder bleiben bewusst out-of-tree
//! hinter dem privaten NDA-Backend-Muster. Box B liefert dazu den
//! offenen Austausch: der BWF-Träger (`bwf`) bettet REOF als
//! `reof`-Chunk in eine Broadcast-Wave-Datei, und hinter Feature
//! `flac` steckt die verlustfreie Liefer-Schiene über System-
//! libFLAC (zur Bau-Zeit entschieden, nicht zur Laufzeit geprüft —
//! so bleibt der Standardbau dependency-frei).
//!
//! Determinismus-Doktrin (wie im Renderer, ohne GPU-Spiegel):
//!
//! * Keine Transzendenten im Audio-Pfad. Der einzige teure
//!   Transzendente-Bedarf (10er-Potenzen für Hall-F Decay und
//!   Sidechain-Kurve) läuft über `pow2` — eine eigene
//!   Exponenten-Spalter-Polynom-`pow` mit fester Klammerung, damit
//!   jeder Build auf jeder Plattform bitgleich mischt.
//! * Keine FMA-Kontraktion: Rust-Compiler kontrahieren per
//!   Vorgabe nicht; die Tore verlassen sich darauf.
//! * Der Mixer ist zustandsbehaftet wie eine echte Audio-Callback:
//!   zweimal dieselbe Aktion am selben Mixer liefert
//!   bitverschiedene Ergebnisse (Nachklänge, Hüllkurven), aber ein
//!   frisch gebauter Mixer mit derselben Aktionsfolge liefert
//!   bitgleiche Frames — das ist das Gate, das die Tore prüfen.
//!
//! Budgets: fester Stimm-Pool, feste Hall-Leitungen, keine
//! Allokation im Frame; Puffer gehören dem Caller.

pub mod backend;
pub mod bus;
pub mod bwf;
pub mod effekte;
#[cfg(feature = "flac")]
pub mod flac;
pub mod immersive;
pub mod mixer;
pub mod noten;
pub mod out;
pub mod pow2;
pub mod raumklang;
pub mod reverb;
pub mod sample;
pub mod sfx;
pub mod spatial;
pub mod stream;
pub mod wav;
pub mod wellen;

pub use backend::Silent;
pub use bus::{Bus, Send, MASTER};
pub use effekte::{echo, hochpass, rezept, ruckwaerts, saettige, tiefpass, vorrat, Rezept};
pub use immersive::{
    decode_reof, encode_reof, open_rt60, route_reverb, EaxPreset, ObjectBlock, ObjectTap,
    ObjectTrack, ReofError, ReofStream, ReverbRoute, SinkCaps, REOF_MAGIC, REOF_VERSION,
};
pub use mixer::{Handle, Mixer, MixerCfg, VoiceCmd};
pub use noten::{
    naechster_halbton, note_hz, raster_zeit, schlag_zeit, schlag_zu_zeit, schnappe, skala,
    stufen_zeit, zeit_auf_stufe, SKALEN_NAMEN,
};
pub use out::{binaural_law, foa_decode_stereo, foa_encode, vbap_51, BinauralLaw, Layout};
pub use raumklang::{
    deckung, lage, tauch_mix, zone_at, Bedeckung, Daempfer, KlangZone, Klanglage, TauchMix, Wand,
};
pub use reverb::Reverb;
pub use sample::Sample;
pub use spatial::{attenuate, dir_of, pan_of, pan_weights, Listener};
pub use stream::{BufferEngine, Chunk, OwnedEngine, VoiceEngine, VoiceFeed, VoiceStream};
pub use wellen::{Adsr, Welle};
