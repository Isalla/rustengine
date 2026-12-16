//! M17 Kasten 2 — Lichtstrom: Radiance Cascades im Stream um die Kamera.
//!
//! Hier sitzt der lebende Konsument des RC-Kerns: [`Lichtstrom`]
//! hält Welt (`RcScene`) und Kaskaden (`RcCascades`) zusammen und
//! führt das Weltfenster über die Kamera. Pro Szenentakt bestimmt
//! [`fenster_fuer`] den Anker auf dem Raster-Snap: Mikrobewegung
//! lässt das Fenster bitgleich ruhen — der Stream schimmert nicht —,
//! ein Schwellensprung schiebt jedes Level um seine Zellzahl
//! (`RcCascades::set_fenster`): das Licht wandert mit, nur die
//! freigelegte Kante wird in den nächsten Zügen neu erlesen. Der
//! Kern bleibt unangetastet — dieses Modul ist die Handhabe, genau
//! wie [`crate::windfeld`] die Handhabe des Feldkerns ist.
//!
//! Headless und deterministisch wie der Kern: kein Fenster, kein
//! Adapter, keine Zeitquelle — Züge pro Takt bringt der Rufer mit.
//! Tore in `tests/lichtstrom.rs`: Mikrobewegung ruht, Kameraspur
//! blendet nicht, frische Kante erblüht, bitgleiche Zwillingsfahrt.

use re_render::gi::{fenster_fuer, RcCascades, RcConfig, RcScene};

/// Bauvorschrift des Lichtstroms.
#[derive(Clone, Debug)]
pub struct StromCfg {
    /// Bauvorschrift der Kaskaden (Startschritt, Winkel, Ambient).
    pub kaskade: RcConfig,
    /// Kantenlänge des Weltfensters in Szenen-Norm, > 0.
    pub weite: f32,
    /// Kaskadenzüge pro Szenentakt (≥ 1).
    pub zuege: usize,
}

impl StromCfg {
    /// Rasterweite für den Kamera-Lauf: eine Level-0-Zelle — jeder
    /// Fenstersprung schiebt das feinste Level um genau eine Zelle.
    pub fn raster_kante(&self, g0: usize) -> f32 {
        self.weite / g0.max(1) as f32
    }
}

/// Der lichtstromführende Szenengriff: Fenster führen, Kaskaden
/// takten, Welt bemalen — alles über eine Handhabe.
#[derive(Clone, Debug)]
pub struct Lichtstrom {
    rc: RcCascades,
    welt: RcScene,
    snap: f32,
    zuege: usize,
    kam: [f32; 2],
}

impl Lichtstrom {
    /// Strom bauen und sofort auf `cam` verankern (ohne Warmzug —
    /// das Feld startet schwarz und erblüht über die ersten Takte).
    /// `snap` ist die Rasterweite des Ankers; bewährt ist
    /// [`StromCfg::raster_kante`] (eine Level-0-Zelle).
    pub fn new(cfg: StromCfg, snap: f32, welt: RcScene, cam: [f32; 2]) -> Self {
        let f = fenster_fuer(cam, cfg.weite, snap);
        let rc = RcCascades::anchored(cfg.kaskade, welt.width, welt.height, f, cfg.weite);
        Self {
            rc,
            welt,
            snap,
            zuege: cfg.zuege.max(1),
            kam: cam,
        }
    }

    /// Ein Szenentakt: Fenster nach Snap-Anker führen (Mikrobewegung
    /// folgtlos, Schwellensprung schiebt zellgenau) und die Kaskaden
    /// `zuege`-mal ziehen. Rückgabe: ob sich das Fenster bewegte.
    pub fn tick(&mut self, cam: [f32; 2]) -> bool {
        self.kam = cam;
        let f = fenster_fuer(cam, self.rc.weite, self.snap);
        let bewegt = f != self.rc.fenster;
        self.rc.set_fenster(f, self.rc.weite);
        self.rc.run(&self.welt, self.zuege);
        bewegt
    }

    /// Die Lese-Tür zum Kaskadenfeld: Konsumenten zapfen
    /// [`RcCascades::sample`] an — dieselbe Weltlage.
    pub fn rc(&self) -> &RcCascades {
        &self.rc
    }

    /// Die Lese-Tür zur Weltkarte.
    pub fn welt(&self) -> &RcScene {
        &self.welt
    }

    /// Die Schreib-Tür: Szenenautoren malen Emitter und Deckung.
    pub fn welt_mut(&mut self) -> &mut RcScene {
        &mut self.welt
    }

    /// Die letzte Kameraspur-Position in Szenen-Norm.
    pub fn kam(&self) -> [f32; 2] {
        self.kam
    }
}
