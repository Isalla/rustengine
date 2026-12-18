//! M19, Box 2: Sichtpuffer und Material-Suche (ADR-0003, Zweitquelle).
//!
//! Der Visibility-Pfad tauscht den Geometrie-Stiefel, nicht den
//! Beleuchtungs-Pass: die Dreiecke schreiben nur noch eine gepackte ID
//! ([`pack_vis`]) plus Tiefe in den Sichtpuffer — 8 Byte/Pixel statt 16
//! (vgl. [`crate::gbuffer::GBufferLayout::visibility_v1`]). Die
//! Oberflaeche holt sich ein spaeterer Materialisierungs-Schritt (GPU:
//! `cs_vis` in `deferred.wgsl`; hier: [`resolve`] und [`fetch`]) per
//! naechstem Texel aus Pool, Instanz-Tabelle und Material-Platte.
//!
//! # Das Wort (Kanalkanon)
//!
//! Das gepackte Sicht-Wort zerlegt die 32 Bit in drei Felder:
//!
//! ```text
//! Bit  31 ...... 17 | 16 ..... 5 | 4 .... 0
//!        Meshlet k  | Schiene s  | Dreieck t
//! ```
//!
//! * `k` — Meshlet-Nummer in [`crate::meshlet::MeshletGeometry::descs`]
//!   (`< 2^15`),
//! * `s` — Instanz-Schiene innerhalb des Drawers (`< 2^12`): zusammen
//!   mit `first_instance` des Indirect-Satzes der Index in der
//!   sichtbaren Liste,
//! * `t` — Dreieck im Meshlet (`< 32`, vgl.
//!   [`crate::meshlet::MSL_MAX_TRIS`]).
//!
//! Die Schienen-Breite begrenzt die Instanzzahl je Drawer auf
//! [`VIS_SLOT_MAX`]; ein Frame mit mehr Instanzen weist [`resolve`]
//! ab (ehrliche Grenze statt stiller Kollision). Das freie Wort
//! [`VIS_EMPTY`] markiert Hintergrund wie der Clear; die einzige
//! Kennung, die es traefe — (groesstes Meshlet, groesste Schiene,
//! dreissigstes Dreieck) — ist unerreichbar, weil [`build_keys`]
//! keine Meshlet-Kennung ueber 32765 zulaesst.
//!
//! # Schluessel-Pool
//!
//! Die Geometrie-Zeichnung bekommt statt Positionen einen Schluessel-
//! Puffer ([`build_keys`]): pro Index-Stelle ein Wort
//! `(k << 11) | (t << 6) | local` mit `t` = Dreieck im Meshlet und
//! `local < 64` (vgl. [`crate::meshlet::MSL_MAX_VERTS`]) — der
//! Dreieckswert im Schluessel ersetzt den experimental-gesperrten
//! `triangle_index` der GPU — und dazu ein identitaeter Index-Puffer.
//! Der Vertex-Shader liest die Position aus dem Meshlet-Vertex-Pool
//! (`vertex_offset + local`) — so bleibt der Indirect-Satz aus
//! Box 1 unveraendert, und die Schluessel tragen alles, was die
//! Materialisierung braucht.
//!
//! # Spiegel-Doktrin
//!
//! [`resolve`] ist der CPU-Spiegel der Geometrie-Zeichnung (Zentrum-
//! Abtastung mit Top-Left-Fuellregel, Tiefen-Test `Less` wie die
//! Pipeline, Backface-Cull wie `FrontFace::Ccw` + `CullMode::Back`),
//! [`fetch`] der Spiegel von `cs_vis`: perspektivisch-richtige
//! Interpolation Zug um Zug zum WGSL-Ausdruck. Randfaelle (Pixel-
//! zentrum auf einer Dreieckskante, Tiefen-Gleichstand, Texel-Grenze)
//! zaehlt der Report — ein Beweislauf erwartet
//! [`ResolveReport::borderline`] = 0; nichtnull meldet die Stelle,
//! statt still zu geraten.
//!
//! Die Material-Platte [`VisMaterial`] spiegelt das WGSL-Record
//! (64 Byte, Zug um Zug zu `struct VisMaterial`); die bindless-artige
//! Palette [`TextureArray`] schichtet gleich grosse RGBA8-Ebenen und
//! tastet sie nach der Naechster-Texel-Regel (Ganzzahl-`floor`,
//! Repeat-Verpackung) — bitgleich zum Nichtfilter-Sampler der GPU, im
//! Geist des M16-Reliefblatts: keine Hardware-Filter-Versprechen.

use crate::gbuffer::{GBufferLayout, Surface};
use crate::gdr::GdrInstance;
use crate::meshlet::MeshletGeometry;
use glam::{Mat4, Vec3};

// ── Das Wort ──────────────────────────────────────────────────────────

/// Breite des Dreieck-Feldes (Bits 0..5): Meshlets haben hoechstens 32
/// Dreiecke, `t` passt in 5 Bit.
pub const VIS_PRIM_BITS: u32 = 5;
/// Breite des Schienen-Feldes (Bits 5..17).
pub const VIS_SLOT_BITS: u32 = 12;
/// Maske des Dreieck-Feldes.
pub const VIS_PRIM_MASK: u32 = (1 << VIS_PRIM_BITS) - 1;
/// Maske des Schienen-Feldes.
pub const VIS_SLOT_MASK: u32 = (1 << VIS_SLOT_BITS) - 1;
/// Kapazitaet des Schienen-Feldes: hochstens so viele Instanzen je
/// Drawer (und je Frame, denn ein Drawer kann alle Instanzen seines
/// Meshes tragen).
pub const VIS_SLOT_MAX: u32 = 1 << VIS_SLOT_BITS;
/// Kapazitaet des Meshlet-Feldes (Bits 17..32).
pub const VIS_MESHLET_MAX: u32 = 1 << (32 - 17);
/// Freier Schluessel: kein Dreieck deckt das Pixel (Clear-Wert).
pub const VIS_EMPTY: u32 = u32::MAX;

/// Packt die Dreierkennung (Meshlet, Schiene, Dreieck) ins Sicht-Wort.
///
/// # Panics
/// In Debug-Bauten bei Werten ueber den Feldgrenzen.
pub const fn pack_vis(meshlet: u32, slot: u32, prim: u32) -> u32 {
    debug_assert!(meshlet < VIS_MESHLET_MAX);
    debug_assert!(slot < VIS_SLOT_MAX);
    debug_assert!(prim < (1 << VIS_PRIM_BITS));
    (meshlet << 17) | (slot << VIS_PRIM_BITS) | prim
}

/// Zerlegt das Sicht-Wort in (Meshlet, Schiene, Dreieck).
pub const fn unpack_vis(v: u32) -> (u32, u32, u32) {
    (
        v >> 17,
        (v >> VIS_PRIM_BITS) & VIS_SLOT_MASK,
        v & VIS_PRIM_MASK,
    )
}

/// Maske des lokalen Vertex-Feldes im Schluessel (`local < 64` wird
/// durch die Meshlet-Grenze gestellt; sechs Bit tragen es).
pub const KEY_LOCAL_MASK: u32 = 0x3f;
/// Maske des Dreieck-Feldes im Schluessel (`t < 32`).
pub const KEY_PRIM_MASK: u32 = 0x1f;

/// Packt den Geometrie-Schluessel `(Meshlet << 11) | (Dreieck << 6) |
/// lokale Stelle`. Der Dreieckswert macht den Schluessel unabhaengig
/// vom experimental-gesperrten `triangle_index`: alle drei Eintraege
/// eines Dreiecks fuellen dieselbe Kennung.
///
/// # Panics
/// In Debug-Bauten bei `local > 63` oder `prim > 31`.
pub const fn pack_key(meshlet: u32, prim: u32, local: u32) -> u32 {
    debug_assert!(local <= KEY_LOCAL_MASK);
    debug_assert!(prim <= KEY_PRIM_MASK);
    (meshlet << 11) | (prim << 6) | local
}

/// Zerlegt den Geometrie-Schluessel in (Meshlet, Dreieck, lokale
/// Stelle).
pub const fn unpack_key(k: u32) -> (u32, u32, u32) {
    (k >> 11, (k >> 6) & KEY_PRIM_MASK, k & KEY_LOCAL_MASK)
}

// ── Schluessel-Pool ───────────────────────────────────────────────────

/// Baut den Schluessel-Puffer zur Meshlet-Geometrie: ein Wort je
/// Index-Stelle (Reihenfolge wie
/// [`MeshletGeometry::indices`](crate::meshlet::MeshletGeometry::indices)),
/// Wert `(k << 8) | local` mit `local` = Stelle im Meshlet-Vertex-
/// block. Die Kapazitaetsgrenzen des Wortes prueft er ernst und meldet
/// sie als Fehler.
pub fn build_keys(geo: &MeshletGeometry) -> Result<Vec<u32>, String> {
    if geo.descs.len() >= VIS_MESHLET_MAX as usize {
        return Err(format!(
            "{} Meshlets ueber der Sicht-Wort-Grenze {}",
            geo.descs.len(),
            VIS_MESHLET_MAX
        ));
    }
    let mut keys = vec![0u32; geo.indices.len()];
    for (k, d) in geo.descs.iter().enumerate() {
        let span = d.tri_count as usize * 3;
        let end = d
            .index_offset
            .checked_add(span as u32)
            .and_then(|e| usize::try_from(e).ok())
            .filter(|e| *e <= geo.indices.len())
            .ok_or_else(|| format!("Meshlet {k} zeigt ueber den Index-Pool"))?;
        if d.vertex_count > crate::meshlet::MSL_MAX_VERTS {
            return Err(format!("Meshlet {k} hat {} Vertexe", d.vertex_count));
        }
        if d.tri_count > crate::meshlet::MSL_MAX_TRIS {
            return Err(format!("Meshlet {k} hat {} Dreiecke", d.tri_count));
        }
        for (j, slot) in keys[d.index_offset as usize..end].iter_mut().enumerate() {
            let pool = geo.indices[d.index_offset as usize + j];
            let local = pool
                .checked_sub(d.vertex_offset)
                .filter(|l| *l < d.vertex_count)
                .ok_or_else(|| format!("Meshlet {k}: Index {pool} ausserhalb des Blocks"))?;
            if local > KEY_LOCAL_MASK {
                return Err(format!("Meshlet {k}: lokale Stelle {local} ueber 63"));
            }
            *slot = pack_key(k as u32, (j / 3) as u32, local);
        }
    }
    Ok(keys)
}

// ── Indirect-Satz und Liste ───────────────────────────────────────────

/// Ein 20-Byte-Satz [`crate::gdr::GdrArgs`] aus dem Indirect-Puffer —
/// dieselben Bytes, die die GPU fuellt, damit der Spiegel exakt deren
/// Entscheidungen nachvollzieht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisArgRow {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

/// Liest Satz `k` (20 Byte, Little-Endian) aus dem Arg-Puffer.
pub fn arg_row(bytes: &[u8], k: usize) -> Option<VisArgRow> {
    let at = k.checked_mul(20)?;
    let w = |i: usize| {
        Some(u32::from_le_bytes(
            bytes.get(at + i * 4..at + i * 4 + 4)?.try_into().ok()?,
        ))
    };
    Some(VisArgRow {
        index_count: w(0)?,
        instance_count: w(1)?,
        first_index: w(2)?,
        base_vertex: w(3)? as i32,
        first_instance: w(4)?,
    })
}

/// Schreibt einen Satz in dieselbe 20-Byte-Form (Beweisaufbau).
pub fn arg_row_bytes(row: &VisArgRow) -> [u8; 20] {
    let mut b = [0u8; 20];
    b[0..4].copy_from_slice(&row.index_count.to_le_bytes());
    b[4..8].copy_from_slice(&row.instance_count.to_le_bytes());
    b[8..12].copy_from_slice(&row.first_index.to_le_bytes());
    b[12..16].copy_from_slice(&(row.base_vertex as u32).to_le_bytes());
    b[16..20].copy_from_slice(&row.first_instance.to_le_bytes());
    b
}

// ── Kamera und Rahmen ─────────────────────────────────────────────────

/// Die Kamera des Sicht-Pfads: Projektions-Matrix und Rastermass. Die
/// Augenposition braucht der Spiegel nicht — die Oberflaeche kommt aus
/// dem Vertex-Pool, nicht aus der Depth-Rekonstruktion.
#[derive(Clone, Copy, Debug)]
pub struct VisCamera {
    pub view_proj: Mat4,
    pub width: u32,
    pub height: u32,
}

/// Der gerasterte Sichtpuffer: ein Wort je Pixel plus die zugehoerige
/// Tiefe (der Beweis vergleicht beide — nicht nur das Wort).
#[derive(Clone, Debug)]
pub struct VisFrame {
    pub width: u32,
    pub height: u32,
    /// Zeilen-major, Zeile 0 = oberste Bildkante (Texturordnung).
    pub buffer: Vec<u32>,
    /// Depth 0..=1 wie im Target (1.0 = fern).
    pub depth: Vec<f32>,
}

impl VisFrame {
    pub fn new(width: u32, height: u32) -> Self {
        let (w, h) = (width.max(1), height.max(1));
        let n = (w * h) as usize;
        Self {
            width: w,
            height: h,
            buffer: vec![VIS_EMPTY; n],
            depth: vec![1.0; n],
        }
    }

    pub fn vis(&self, x: u32, y: u32) -> u32 {
        self.buffer[(y * self.width + x) as usize]
    }

    pub fn depth_at(&self, x: u32, y: u32) -> f32 {
        self.depth[(y * self.width + x) as usize]
    }

    /// Das deponierte Wort, zerlegt; `None` am freien Pixel.
    pub fn decode(&self, x: u32, y: u32) -> Option<(u32, u32, u32)> {
        let v = self.vis(x, y);
        (v != VIS_EMPTY).then(|| unpack_vis(v))
    }
}

// ── Rasterung: der CPU-Spiegel der Geometrie-Zeichnung ────────────────

/// Bericht eines [`resolve`]-Laufs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResolveReport {
    /// Dreiecke in offenen Drawern ueber alle Schienen.
    pub tris: u32,
    /// Verworfen: rueckwaertsgewandt oder entartet (Cull wie die
    /// Pipeline).
    pub culled: u32,
    /// Pixel, die abgedeckt und geschrieben wurden.
    pub shaded: u32,
    /// Randfaelle: Pixelzentrum naeher als [`VIS_BORDERLINE_PX`] an
    /// einer Kante, Tiefen-Gleichstand oder entartete Projektion. Ein
    /// Beweislauf erwartet null; sonst meldet der Zaehler die Stelle.
    pub borderline: u32,
}

/// Unterhalb dieser Kanten-Entfernung (in Pixeln) gilt ein Zentrum als
/// randlaeufig: die Rundungs-Unschaerfe der Matrix-Kette liegt eine
/// Groessenordnung darueber, jenseits der Grenze sehen beide Seiten
/// dasselbe Ergebnis.
pub const VIS_BORDERLINE_PX: f32 = 2e-3;

#[derive(Clone, Copy)]
struct Proj {
    /// Pixel-Position (y von oben, Rasterordnung des Targets).
    px: [f32; 2],
    /// clip.w — Gewicht der perspektivisch-richtigen Interpolation.
    w: f32,
    /// Normierte Geraetentiefe clip.z/clip.w.
    ndc_z: f32,
}

/// Projiziert Welt-Position ins Pixel-Raster: dieselbe Kette wie der
/// Vertex-Shader — `vp_world` ist die einmal gebildete Verbund-Matrix
/// `view_proj * world`, dann Viewport mit y-Kippung (Zeile 0 = oben).
fn project_point(vp_world: &Mat4, p: [f32; 3], width: u32, height: u32) -> Proj {
    let clip = *vp_world * Vec3::from(p).extend(1.0);
    let inv = 1.0 / clip.w;
    Proj {
        px: [
            (clip.x * inv * 0.5 + 0.5) * width as f32,
            (0.5 - clip.y * inv * 0.5) * height as f32,
        ],
        w: clip.w,
        ndc_z: clip.z * inv,
    }
}

fn edge(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Traegt ein Dreieck (Pixel-Koordinaten, y von oben, orientiert dass
/// `s * Flaeche > 0`) das Pixelzentrum `c` — Zentrum-Abtastung mit
/// Top-Left-Fuellregel wie der Rasterizer: Null auf einer Kante zaehlt
/// nur, wenn die Kante obere oder linke Berandung ist (das Innere,
/// Richtung wachsenden Kantenfunktion-Wertes, liegt unten bzw. rechts).
/// Rueckgabe: (bedeckt, randlaeufig).
fn covers(p: &[[f32; 2]; 3], c: [f32; 2], s: f32) -> (bool, bool) {
    let mut cov = true;
    let mut border = false;
    for i in 0..3 {
        let a = p[i];
        let b = p[(i + 1) % 3];
        let e = s * edge(a, b, c);
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len > 0.0 && e.abs() / len < VIS_BORDERLINE_PX {
            border = true;
        }
        if e < 0.0 {
            return (false, border);
        }
        if e == 0.0 {
            let de_dy = s * (b[0] - a[0]);
            let de_dx = -s * (b[1] - a[1]);
            if !(de_dy > 0.0 || (de_dy == 0.0 && de_dx > 0.0)) {
                cov = false;
            }
        }
    }
    (cov, border)
}

/// Rohe (bildschirm-lineare) Baryzentrik am Pixelzentrum: Kanten-
/// produkt der Gegenkante durch die Flaechengroesse. Die Geraetentiefe
/// interpoliert linear im Bildschirmraum — dafuer sind diese Gewichte
/// das richtige Werkzeug, Attribute nicht (dafuer [`perspective`]).
fn screen_bary(e: [[f32; 2]; 3], c: [f32; 2], s: f32, area_abs: f32) -> [f32; 3] {
    let mut l = [0f32; 3];
    for j in 0..3 {
        l[j] = s * edge(e[(j + 1) % 3], e[(j + 2) % 3], c) / area_abs;
    }
    l
}

/// Perspektivisch-richtige Gewichte aus den rohen Bary-Zahlen und den
/// clip.w der Eckpunkte — Zug um Zug zum WGSL-Ausdruck in `cs_vis`:
/// `g_j = l_j / w_j`, normiert. Rueckgabe: (Gewichte je Vertex,
/// Randfall-Anzeige bei entarteter Projektion).
fn perspective(l: [f32; 3], w: [f32; 3]) -> ([f32; 3], bool) {
    let mut g = [0f32; 3];
    let mut sum = 0f32;
    for j in 0..3 {
        if w[j] == 0.0 || !w[j].is_finite() {
            return ([0f32; 3], true);
        }
        g[j] = l[j] / w[j];
        sum += g[j];
    }
    if sum == 0.0 || !sum.is_finite() {
        return ([0f32; 3], true);
    }
    for v in g.iter_mut() {
        *v /= sum;
    }
    (g, false)
}

/// Raestert einen Indirect-Satz (Meshlet `k`) ueber den Rahmen.
/// `vp_worlds[i] = view_proj * instances[i].world` — die Verbund-Matrix
/// je Instanz einmal gerechnet, wie der Shader sie je Vertex faellt.
#[allow(clippy::too_many_arguments)]
fn raster_meshlet(
    geo: &MeshletGeometry,
    keys: &[u32],
    vp_worlds: &[Mat4],
    list: &[u32],
    row: &VisArgRow,
    k: usize,
    frame: &mut VisFrame,
    rep: &mut ResolveReport,
) -> Result<(), String> {
    let d = &geo.descs[k];
    if row.index_count != 3 * d.tri_count {
        return Err(format!(
            "Meshlet {k}: Satz nennt {} Indizes, Desk sagt {}",
            row.index_count,
            3 * d.tri_count
        ));
    }
    if row.first_index != d.index_offset {
        return Err(format!(
            "Meshlet {k}: Satz nennt first_index {}, Desk zeigt auf {}",
            row.first_index, d.index_offset
        ));
    }
    if row.base_vertex != 0 {
        return Err(format!("Meshlet {k}: base_vertex unterstuetzt nur 0"));
    }
    if row.instance_count > VIS_SLOT_MAX {
        return Err(format!(
            "Meshlet {k}: {} Schienen ueber {VIS_SLOT_MAX}",
            row.instance_count
        ));
    }
    for slot in 0..row.instance_count {
        let li = (row.first_instance + slot) as usize;
        let &inst = list
            .get(li)
            .ok_or_else(|| format!("Meshlet {k}: Liste zu kurz fuer Stelle {li}"))?;
        if inst == u32::MAX {
            return Err(format!("Meshlet {k}: freier Listeneintrag an Stelle {li}"));
        }
        let w = *vp_worlds
            .get(inst as usize)
            .ok_or_else(|| format!("Instanz {inst} ausserhalb der Tabelle"))?;
        let head = pack_vis(k as u32, slot, 0);
        for t in 0..d.tri_count {
            rep.tris += 1;
            let base = (row.first_index + 3 * t) as usize;
            let mut pr = [Proj {
                px: [0.0; 2],
                w: 0.0,
                ndc_z: 0.0,
            }; 3];
            for (j, pj) in pr.iter_mut().enumerate() {
                let key = *keys
                    .get(base + j)
                    .ok_or_else(|| format!("Meshlet {k} Dreieck {t}: Schluessel {base} fehlt"))?;
                let (kk, kp, local) = unpack_key(key);
                if kk != k as u32 {
                    return Err(format!("Schluessel an {base} gehoert zu Meshlet {kk}"));
                }
                if kp != t {
                    return Err(format!(
                        "Schluessel an {base} nennt Dreieck {kp}, die Schleife lief bei {t}"
                    ));
                }
                let v = &geo.vertices[(d.vertex_offset + local) as usize];
                *pj = project_point(&w, v.pos, frame.width, frame.height);
            }
            let p = [pr[0].px, pr[1].px, pr[2].px];
            // Backface-Cull und Entartung wie die Pipeline (FrontFace
            // Ccw in NDC; die y-Kippung kehrt das Vorzeichen: vorne =
            // Flaeche < 0 im Pixelraum).
            let area = edge(p[0], p[1], p[2]);
            // Vorderseite ist Flaeche < 0; NaN (entartet) zaehlt als
            // weg — gleich wie frueher `!(area < 0.0)`.
            if area.is_nan() || area >= 0.0 {
                rep.culled += 1;
                continue;
            }
            let s = -1.0f32;
            let area_abs = -area;
            let mut mn = [f32::MAX; 2];
            let mut mx = [f32::MIN; 2];
            for q in &p {
                for a in 0..2 {
                    mn[a] = mn[a].min(q[a]);
                    mx[a] = mx[a].max(q[a]);
                }
            }
            let x0 = mn[0].max(0.0).floor() as u32;
            let x1 = (mx[0].max(0.0).ceil() as u32).min(frame.width);
            let y0 = mn[1].max(0.0).floor() as u32;
            let y1 = (mx[1].max(0.0).ceil() as u32).min(frame.height);
            for py in y0..y1 {
                for px in x0..x1 {
                    let c = [px as f32 + 0.5, py as f32 + 0.5];
                    let (cov, border) = covers(&p, c, s);
                    if !cov {
                        continue;
                    }
                    // Die Geraetentiefe interpoliert linear im
                    // Bildschirmraum (perspective-correct sind die
                    // Attribute; depth nicht).
                    let lb = screen_bary(p, c, s, area_abs);
                    let z = lb[0] * pr[0].ndc_z + lb[1] * pr[1].ndc_z + lb[2] * pr[2].ndc_z;
                    let border2 = false;
                    let idx = (py * frame.width + px) as usize;
                    let old = frame.depth[idx];
                    if z.is_nan() || z >= old {
                        // Pipeline-Vergleich: Less. Tiefer Gleichstand
                        // (ebene Doppelbelegung) ist keine beweisbare
                        // Entscheidung — melden, nicht raten.
                        if (z - old).abs() < 1e-9 {
                            rep.borderline += 1;
                        }
                        continue;
                    }
                    frame.depth[idx] = z;
                    frame.buffer[idx] = head | t;
                    rep.shaded += 1;
                    if border || border2 || (z - old).abs() < 1e-9 {
                        rep.borderline += 1;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Raestert die Entscheide (Indirect-Saetze + sichtbare Liste) in den
/// Rahmen — der CPU-Spiegel der GPU-Geometrie-Zeichnung mit
/// Schluessel-Pool.
pub fn resolve(
    cam: &VisCamera,
    geo: &MeshletGeometry,
    keys: &[u32],
    instances: &[GdrInstance],
    list: &[u32],
    args: &[u8],
    frame: &mut VisFrame,
) -> Result<ResolveReport, String> {
    if keys.len() != geo.indices.len() {
        return Err(format!(
            "Schluessel-Puffer {} passt nicht zum Index-Pool {}",
            keys.len(),
            geo.indices.len()
        ));
    }
    if instances.len() > VIS_SLOT_MAX as usize {
        return Err(format!(
            "{} Instanzen ueber der Schienen-Grenze {VIS_SLOT_MAX}",
            instances.len()
        ));
    }
    let vp_worlds: Vec<Mat4> = instances.iter().map(|i| cam.view_proj * i.world).collect();
    let mut rep = ResolveReport::default();
    for k in 0..geo.descs.len() {
        let row = arg_row(args, k).ok_or_else(|| format!("Arg-Puffer zu kurz fuer Meshlet {k}"))?;
        if row.instance_count == 0 || row.index_count == 0 {
            continue;
        }
        raster_meshlet(geo, keys, &vp_worlds, list, &row, k, frame, &mut rep)?;
    }
    Ok(rep)
}

// ── Material-Platte und Textur-Palette ────────────────────────────────

/// Sentinel in [`VisMaterial::base_layer`]: keine Palette — die Albedo
/// bleibt Konstante (Kanal-Paritaet zum Maschen-Pfad).
pub const VIS_NO_TEXTURE: u32 = u32::MAX;

/// Groesse des Material-Records in Bytes (WGSL `struct VisMaterial`).
pub const VIS_MAT_BYTES: usize = 64;

/// Ein Material-Record: die Platte, die der Materialisierungs-Schritt
/// je Instanz liest. Der neutrale Aufbau aus der Instanz
/// ([`VisMaterial::from_instance`]) ist der ehrliche Spiegel des
/// Inline-Materials — damit ist die Paritaet zum Maschen-Pfad
/// strukturell, nicht vereinbart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisMaterial {
    /// rgb = Albedo (linear), a = Metallic — wie `GdrInstance::albedo`.
    pub albedo: [f32; 4],
    /// x = Roughness, y = Material-ID/255 — wie `GdrInstance::params`.
    pub params: [f32; 4],
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    /// Palette-Schicht der Albedo; [`VIS_NO_TEXTURE`] = Konstante.
    pub base_layer: u32,
    /// Mischung Konstante/Palette → Graph-Programm (0 = Graph aus,
    /// 1 = Graph durch; dazwischen dokumentierte Naeherung).
    pub graph_mix: f32,
}

impl VisMaterial {
    /// Neutraler Spiegel des Inline-Materials einer Instanz.
    pub fn from_instance(inst: &GdrInstance) -> Self {
        Self {
            albedo: inst.albedo,
            params: inst.params,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: VIS_NO_TEXTURE,
            graph_mix: 0.0,
        }
    }

    /// Bytes in WGSL-Reihenfolge (vec4, vec4, vec2, vec2, u32, f32,
    /// Fuellmaterial auf 64 Byte).
    pub fn bytes(&self) -> [u8; VIS_MAT_BYTES] {
        let mut b = [0u8; VIS_MAT_BYTES];
        let mut put = |off: usize, vals: &[f32]| {
            for (i, v) in vals.iter().enumerate() {
                b[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        };
        put(0, &self.albedo);
        put(16, &self.params);
        put(32, &self.uv_scale);
        put(40, &self.uv_offset);
        b[48..52].copy_from_slice(&self.base_layer.to_le_bytes());
        b[52..56].copy_from_slice(&self.graph_mix.to_le_bytes());
        b
    }

    /// Gegenstueck zu [`VisMaterial::bytes`].
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < VIS_MAT_BYTES {
            return None;
        }
        let f =
            |i: usize| -> Option<f32> { Some(f32::from_le_bytes(b[i..i + 4].try_into().ok()?)) };
        let u =
            |i: usize| -> Option<u32> { Some(u32::from_le_bytes(b[i..i + 4].try_into().ok()?)) };
        Some(Self {
            albedo: [f(0)?, f(4)?, f(8)?, f(12)?],
            params: [f(16)?, f(20)?, f(24)?, f(28)?],
            uv_scale: [f(32)?, f(36)?],
            uv_offset: [f(40)?, f(44)?],
            base_layer: u(48)?,
            graph_mix: f(52)?,
        })
    }
}

/// Die bindless-artige Palette: gleich grosse RGBA8-Ebenen, getastet
/// nach Naechster-Texel-Regel in reiner Ganzzahl-Rechnung — bitgleich
/// zum Nichtfilter-Sampler der GPU, wie beim M16-Reliefblatt ohne
/// Hardware-Filter-Versprechen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureArray {
    pub width: u32,
    pub height: u32,
    /// RGBA8 je Ebene, Zeilen-major.
    pub layers: Vec<Vec<u8>>,
}

impl TextureArray {
    pub fn new(width: u32, height: u32, layers: Vec<Vec<u8>>) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("Palette braucht Masse > 0".into());
        }
        if layers.is_empty() {
            return Err("Palette ohne Ebenen".into());
        }
        let want = (width * height * 4) as usize;
        for (i, l) in layers.iter().enumerate() {
            if l.len() != want {
                return Err(format!(
                    "Palette-Ebene {i}: {} Bytes, erwartet {want}",
                    l.len()
                ));
            }
        }
        Ok(Self {
            width,
            height,
            layers,
        })
    }

    /// Palette aus einfarbigen Ebenen (Beweisbau).
    pub fn solid(colors: &[[u8; 4]], width: u32, height: u32) -> Self {
        let layers: Vec<Vec<u8>> = colors
            .iter()
            .map(|c| {
                let mut v = Vec::with_capacity((width * height * 4) as usize);
                for _ in 0..width * height {
                    v.extend_from_slice(c);
                }
                v
            })
            .collect();
        Self {
            width,
            height,
            layers,
        }
    }

    /// Naechster Texel der Ebene bei `uv` (Repeat-Verpackung durch
    /// Ganzzahl-`floor`, M16-Regel).
    pub fn sample(&self, layer: u32, uv: [f32; 2]) -> [u8; 4] {
        let l = self.layers[layer as usize].as_slice();
        let tx = wrap_floor(uv[0], self.width);
        let ty = wrap_floor(uv[1], self.height);
        let i = ((ty * self.width + tx) as usize) * 4;
        [l[i], l[i + 1], l[i + 2], l[i + 3]]
    }

    /// Dasselbe in normierten f32-Werten (Unorm-Dekodierung durch
    /// 255-Teilung — exakt wie die Hardware bei 8-Bit-Norm).
    pub fn sample_f32(&self, layer: u32, uv: [f32; 2]) -> [f32; 4] {
        self.sample(layer, uv).map(|b| b as f32 / 255.0)
    }
}

/// Naechster Texelindex mit Repeat: `floor(u * seite)` modulo seite in
/// exakter Ganzzahl-Rechnung.
fn wrap_floor(u: f32, seite: u32) -> u32 {
    let t = (u * seite as f32).floor();
    // f32-Boden in i64 ueberfuehren; exotische uv klemmen an der
    // Integer-Grenze statt zu uberlaufen.
    let ti = if t >= 2_147_483_000.0 {
        2_147_483_000i64
    } else if t <= -2_147_483_000.0 {
        -2_147_483_000i64
    } else {
        t as i64
    };
    let s = seite as i64;
    ((ti % s) + s) as u32 % seite
}

// ── Abruf: der CPU-Spiegel von cs_vis ─────────────────────────────────

/// Ergebnis eines [`fetch`]-Abrufs: alles, was die Materialisierung
/// bestimmt — Bary, Attribute, Record, Texel und die gemischten
/// Oberflaechen-Werte.
#[derive(Clone, Debug, PartialEq)]
pub struct PixelTrace {
    pub meshlet: u32,
    pub slot: u32,
    pub prim: u32,
    pub instance: u32,
    /// Gewichte der drei Pool-Vertexe (Summe 1).
    pub bary: [f32; 3],
    /// Interpolierte Texturkoordinate (vor Record-Transformation).
    pub uv: [f32; 2],
    /// Transformierte Koordinate `uv * scale + offset`.
    pub uv_q: [f32; 2],
    /// Aus dem Pool interpoliert und normiert.
    pub normal: [f32; 3],
    pub world: [f32; 3],
    pub record: VisMaterial,
    /// Palette-Texel in f32; weisse Konstante bei [`VIS_NO_TEXTURE`].
    pub tex: [f32; 4],
    /// Oberflaeche nach Record und Graph-Mischung — die Werte, die in
    /// den G-Buffer wandern (vor Oktaeder-Kodierung).
    pub albedo: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub material_id: f32,
}

/// Graph-Ausgabe eines Materialprogramms — dieselben Kanaele wie
/// `MaterialAus` des Generators (basis, metallisch, rauh).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphOut {
    pub basis: [f32; 4],
    pub metallisch: f32,
    pub rauh: f32,
}

/// Randfall-Zaehler des [`fetch`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FetchAudit {
    /// Texel-Grenze: uv-Lage innerhalb `1e-4` Texel von einer Ganzen.
    pub texel_borderline: u32,
}

/// Holt die Oberflaeche des Pixels — der Spiegel von `cs_vis`: Wort
/// zerlegen, Liste und Pool lesen, perspektivisch interpolieren,
/// Record und Palette anwenden. `graph` ist `Some`, wenn das gebundene
/// Materialprogramm laeuft (CPU-Interpreter des Editors); sonst gilt
/// allein die Record-Ebene.
#[allow(clippy::too_many_arguments)]
pub fn fetch(
    cam: &VisCamera,
    geo: &MeshletGeometry,
    keys: &[u32],
    instances: &[GdrInstance],
    list: &[u32],
    args: &[u8],
    materials: &[VisMaterial],
    array: Option<&TextureArray>,
    frame: &VisFrame,
    x: u32,
    y: u32,
    graph: Option<GraphOut>,
    audit: &mut FetchAudit,
) -> Result<Option<PixelTrace>, String> {
    let v = frame.vis(x, y);
    if v == VIS_EMPTY {
        return Ok(None);
    }
    let (k, slot, prim) = unpack_vis(v);
    let d = geo
        .descs
        .get(k as usize)
        .ok_or_else(|| format!("Sichtwort zeigt auf Meshlet {k} ausserhalb"))?;
    let row = arg_row(args, k as usize).ok_or("Arg-Puffer zu kurz")?;
    let inst = *list
        .get((row.first_instance + slot) as usize)
        .ok_or("Schienen-Stelle ausserhalb der Liste")?;
    let instance = *instances
        .get(inst as usize)
        .ok_or("Instanz ausserhalb der Tabelle")?;
    let vp_world = cam.view_proj * instance.world;
    let mut pr = [Proj {
        px: [0.0; 2],
        w: 0.0,
        ndc_z: 0.0,
    }; 3];
    let mut uv = [[0f32; 2]; 3];
    let mut nrm = [[0f32; 3]; 3];
    let mut pos = [[0f32; 3]; 3];
    let base = (d.index_offset + 3 * prim) as usize;
    for j in 0..3 {
        let key = *keys
            .get(base + j)
            .ok_or_else(|| format!("Schluessel {base} fehlt"))?;
        let (kk, kp, local) = unpack_key(key);
        if kk != k || kp != prim {
            return Err(format!(
                "Schluessel an {base} nennt ({kk}, {kp}) statt ({k}, {prim})"
            ));
        }
        let vtx = &geo.vertices[(d.vertex_offset + local) as usize];
        pr[j] = project_point(&vp_world, vtx.pos, cam.width, cam.height);
        uv[j] = vtx.uv;
        nrm[j] = vtx.nrm;
        pos[j] = vtx.pos;
    }
    let p = [pr[0].px, pr[1].px, pr[2].px];
    let area = edge(p[0], p[1], p[2]);
    if area.is_nan() || area >= 0.0 {
        return Err("Pixel liegt laut Spiegel nicht auf der Vorderseite".into());
    }
    let lb = screen_bary(p, [x as f32 + 0.5, y as f32 + 0.5], -1.0, -area);
    let (l, _border) = perspective(lb, [pr[0].w, pr[1].w, pr[2].w]);
    let mut uvi = [0f32; 2];
    let mut n = [0f32; 3];
    let mut wl = [0f32; 3];
    for j in 0..3 {
        uvi[0] += l[j] * uv[j][0];
        uvi[1] += l[j] * uv[j][1];
        for a in 0..3 {
            n[a] += l[j] * nrm[j][a];
            wl[a] += l[j] * pos[j][a];
        }
    }
    let nl = Vec3::from(n);
    let len = nl.length();
    if len <= f32::MIN_POSITIVE {
        return Err("entartete interpolierte Normale".into());
    }
    // Die Normale geht ins Welt — Zug um Zug zu `cs_vis`: gb1 traegt
    // Weltnormalen, nicht Objekt-Normalen.
    let normal = instance
        .world
        .transform_vector3(nl / len)
        .normalize()
        .to_array();
    let record = *materials
        .get(inst as usize)
        .ok_or("Material-Platte kuerzer als die Instanz-Tabelle")?;
    let uv_q = [
        uvi[0] * record.uv_scale[0] + record.uv_offset[0],
        uvi[1] * record.uv_scale[1] + record.uv_offset[1],
    ];
    let tex = if record.base_layer == VIS_NO_TEXTURE {
        [1.0; 4]
    } else {
        let a = array.ok_or_else(|| {
            format!(
                "Record zeigt auf Palette-Schicht {}, aber keine Palette gebunden",
                record.base_layer
            )
        })?;
        if record.base_layer as usize >= a.layers.len() {
            return Err(format!(
                "Palette-Schicht {} ueber {}",
                record.base_layer,
                a.layers.len()
            ));
        }
        // Randfall-Audit: nahe an einer Texelgrenze koennte die GPU
        // wegen Rundung eine andere Zelle erwischen.
        for (u, seite) in [(uv_q[0], a.width as f32), (uv_q[1], a.height as f32)] {
            let t = u * seite;
            if (t - t.round()).abs() < 1e-4 {
                audit.texel_borderline += 1;
            }
        }
        a.sample_f32(record.base_layer, uv_q)
    };
    // Mischung: Record (mit Palette) → Graph bei graph_mix.
    let base_rgb = [
        record.albedo[0] * tex[0],
        record.albedo[1] * tex[1],
        record.albedo[2] * tex[2],
    ];
    let (albedo, metallic, roughness) = match graph {
        None => (base_rgb, record.albedo[3], record.params[0]),
        Some(g) => {
            let m = record.graph_mix;
            let mix = |a: f32, b: f32| a + (b - a) * m;
            (
                [
                    mix(base_rgb[0], g.basis[0]),
                    mix(base_rgb[1], g.basis[1]),
                    mix(base_rgb[2], g.basis[2]),
                ],
                mix(record.albedo[3], g.metallisch),
                mix(record.params[0], g.rauh),
            )
        }
    };
    Ok(Some(PixelTrace {
        meshlet: k,
        slot,
        prim,
        instance: inst,
        bary: l,
        uv: uvi,
        uv_q,
        normal,
        world: wl,
        record,
        tex,
        albedo,
        metallic,
        roughness,
        material_id: record.params[1],
    }))
}

/// Die G-Buffer-Bytes, die der Spiegel fuer einen [`PixelTrace`]
/// voraussagt — ueber die Layout-Referenz [`GBufferLayout::deferred_v1`]
/// (dieselbe Quantisierung wie der GPU-Store: Runde auf 1/255).
pub fn predict_gbuffer(t: &PixelTrace) -> Vec<[u8; 4]> {
    let layout = GBufferLayout::deferred_v1();
    let s = Surface {
        albedo: t.albedo,
        metallic: t.metallic,
        roughness: t.roughness,
        normal: Vec3::from(t.normal),
        material_id: (t.material_id * 255.0).round() as u8,
        velocity: [0.0, 0.0],
    };
    layout
        .pack(&s)
        .iter()
        .map(|row| row.map(|v| (v * 255.0).round() as u8))
        .collect()
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use re_core::mesh::Mesh;

    /// Ein Rechteck in der XY-Ebene bei z = -3, der Kamera zugewandt
    /// (Normale +Z), 1 × 0.75 — die ungerade, rationale Seitenlaenge
    /// haelt die Diagonale strukturell von Pixelzenternen fern
    /// (perspektivisch affine Ebene: Steigung 3/4 trifft nie eine
    /// halbzahlige Zentrumslage).
    fn card() -> Mesh {
        Mesh {
            name: "card".into(),
            positions: vec![
                [-0.5, -0.375, -3.0],
                [0.5, -0.375, -3.0],
                [0.5, 0.375, -3.0],
                [-0.5, 0.375, -3.0],
            ],
            normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
            uvs: Some(vec![[0.37, 0.73]; 4]),
            indices: Some(vec![0, 1, 2, 0, 2, 3]),
            skin: None,
            stamp: 0,
        }
    }

    fn inst() -> GdrInstance {
        GdrInstance {
            world: Mat4::IDENTITY,
            center: Vec3::new(0.0, 0.0, -3.0),
            half: Vec3::splat(0.8),
            albedo: [0.5, 0.25, 0.75, 0.0],
            params: [0.4, 1.0, 0.0, 0.0],
            mesh: 0,
        }
    }

    fn cam() -> VisCamera {
        VisCamera {
            view_proj: Mat4::perspective_rh(std::f32::consts::FRAC_PI_3, 1.0, 0.1, 100.0),
            width: 64,
            height: 64,
        }
    }

    /// Ein-Satz-Arg-Puffer fuer die Einzel-Meshlet-Geometrie.
    fn solo_args(geo: &MeshletGeometry, count: u32) -> Vec<u8> {
        let d = &geo.descs[0];
        arg_row_bytes(&VisArgRow {
            index_count: 3 * d.tri_count,
            instance_count: count,
            first_index: d.index_offset,
            base_vertex: 0,
            first_instance: 0,
        })
        .to_vec()
    }

    #[test]
    fn wort_packt_und_zerlegt() {
        // Obergrenze des Meshlet-Feldes im Spiegel: build_keys laesst
        // nur descs.len() < VIS_MESHLET_MAX zu, also ist 32765 die
        // hoechste erreichbare Kennung — die Kombination (32767,
        // 4095, 31), die das freie Wort traefe, ist strukturell aus.
        let kmax = VIS_MESHLET_MAX - 2;
        for k in [0u32, 1, 7, kmax] {
            for s in [0u32, 5, VIS_SLOT_MAX - 1] {
                for t in [0u32, 9, 31] {
                    let v = pack_vis(k, s, t);
                    assert_eq!(unpack_vis(v), (k, s, t), "k={k} s={s} t={t}");
                    assert_ne!(v, VIS_EMPTY);
                }
            }
        }
        // Die einzige Kollisionskombination — dokumentiert, durch
        // build_keys unerreichbar.
        assert_eq!(
            pack_vis(VIS_MESHLET_MAX - 1, VIS_SLOT_MAX - 1, 31),
            VIS_EMPTY
        );
    }

    #[test]
    fn baumeister_weist_die_grenze_zurueck() {
        // Ein kuenstlicher Geo-Satz an der Wort-Grenze: build_keys
        // muss ihn abweisen, bevor je ein Wort das freie traf.
        let m = card();
        let mut geo = crate::meshlet::build(&[&m]);
        let proto = geo.descs[0];
        for _ in 0..(VIS_MESHLET_MAX - 1) {
            geo.descs.push(proto);
        }
        assert_eq!(geo.descs.len(), VIS_MESHLET_MAX as usize);
        assert!(build_keys(&geo).is_err());
    }

    #[test]
    fn schluessel_spiegelt_den_pool() {
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        assert_eq!(keys.len(), geo.indices.len());
        for (k, d) in geo.descs.iter().enumerate() {
            for j in 0..d.tri_count * 3 {
                let (kk, kp, local) = unpack_key(keys[(d.index_offset + j) as usize]);
                assert_eq!(kk, k as u32);
                assert_eq!(kp, j / 3, "Dreieckswert im Schluessel");
                assert!(local < d.vertex_count);
                let pool = geo.indices[(d.index_offset + j) as usize];
                assert_eq!(pool, d.vertex_offset + local);
            }
        }
    }

    #[test]
    fn aufloesung_trifft_die_karte() {
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let insts = [inst()];
        let args = solo_args(&geo, 1);
        let mut frame = VisFrame::new(64, 64);
        let rep = resolve(&cam(), &geo, &keys, &insts, &[0], &args, &mut frame).expect("resolve");
        assert!(rep.shaded > 200, "berichtet: {rep:?}");
        assert_eq!(rep.borderline, 0, "kein Randfall im Beweisaufbau");
        // Bildmitte trifft die Karte; das Eckfeld bleibt frei.
        let (k, s, t) = frame.decode(32, 32).expect("Mitte bedeckt");
        assert_eq!((k, s), (0, 0));
        assert!(t < geo.descs[0].tri_count);
        assert!(frame.decode(1, 1).is_none());
        // Ebene bei z = -3: identische Tiefe ueberall auf der Karte.
        let z = frame.depth_at(32, 32);
        assert!(z > 0.0 && z < 1.0, "z={z}");
        assert_eq!(frame.depth_at(30, 30), z);
    }

    #[test]
    fn rueckseite_cullt() {
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let mut i = inst();
        // Spiegelung an x: Windung kehrt sich, die Karte zeigt weg.
        i.world = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let args = solo_args(&geo, 1);
        let mut frame = VisFrame::new(64, 64);
        let rep = resolve(&cam(), &geo, &keys, &[i], &[0], &args, &mut frame).expect("resolve");
        assert_eq!(rep.shaded, 0, "Rueckseite muss cullen: {rep:?}");
        assert!(rep.culled > 0);
    }

    #[test]
    fn tiefen_test_haelt_die_naehere_karte() {
        // Zwei Karten uebereinander, ein Meshlet, zwei Schienen: die
        // Zeichnung entscheidet der Tiefen-Test `Less`, in beide
        // Richtungen bewiesen.
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let near = GdrInstance {
            world: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5)),
            ..inst()
        };
        let far = inst();
        let d = &geo.descs[0];
        let args = arg_row_bytes(&VisArgRow {
            index_count: 3 * d.tri_count,
            instance_count: 2,
            first_index: d.index_offset,
            base_vertex: 0,
            first_instance: 0,
        })
        .to_vec();
        // Naehere zuerst: die fernere Scheibe muss am Less-Test
        // scheitern — das Wort nennt Schiene 0.
        let mut frame = VisFrame::new(64, 64);
        let rep = resolve(
            &cam(),
            &geo,
            &keys,
            &[near, far],
            &[0, 1],
            &args,
            &mut frame,
        )
        .expect("resolve");
        assert!(rep.shaded > 200, "berichtet: {rep:?}");
        let (k, s, _) = frame.decode(32, 32).expect("Mitte bedeckt");
        assert_eq!((k, s), (0, 0), "die naehere Karte muss gewinnen");
        // Ferne zuerst: die naehere ueberschreibt — jetzt Schiene 1.
        let mut frame = VisFrame::new(64, 64);
        resolve(
            &cam(),
            &geo,
            &keys,
            &[near, far],
            &[1, 0],
            &args,
            &mut frame,
        )
        .expect("resolve");
        let (k, s, _) = frame.decode(32, 32).expect("Mitte bedeckt");
        assert_eq!((k, s), (0, 1), "die naehere Karte muss ueberschreiben");
    }

    #[test]
    fn materialplatte_haelt_bytes() {
        let r = VisMaterial {
            albedo: [0.1, 0.2, 0.3, 0.4],
            params: [0.5, 0.6, 0.7, 0.8],
            uv_scale: [2.0, 3.0],
            uv_offset: [-0.25, 0.125],
            base_layer: 7,
            graph_mix: 1.0,
        };
        assert_eq!(VisMaterial::from_bytes(&r.bytes()).unwrap(), r);
        let n = VisMaterial::from_instance(&inst());
        assert_eq!(n.base_layer, VIS_NO_TEXTURE);
        assert_eq!(n.graph_mix, 0.0);
        assert_eq!(n.albedo, [0.5, 0.25, 0.75, 0.0]);
    }

    #[test]
    fn palette_abtastet_nach_ganzzahlregel() {
        let a = TextureArray::solid(
            &[[10, 20, 30, 255], [200, 210, 220, 255], [1, 2, 3, 4]],
            4,
            4,
        );
        assert_eq!(a.sample(1, [0.125, 0.125]), [200, 210, 220, 255]);
        assert_eq!(a.sample(2, [1.125, 2.125]), [1, 2, 3, 4]);
        assert_eq!(a.sample(0, [-0.125, -0.125]), [10, 20, 30, 255]);
        let mut one = vec![0u8; 4 * 4 * 4];
        one[32..36].copy_from_slice(&[99, 0, 0, 0]); // Texel (0, 2)
        let b = TextureArray::new(4, 4, vec![one]).unwrap();
        assert_eq!(b.sample(0, [0.1, 0.625])[0], 99);
        assert!(TextureArray::new(2, 2, vec![vec![0u8; 3]]).is_err());
    }

    #[test]
    fn abruf_malt_dieselbe_oberflaeche() {
        // Paritaets-Konfiguration: Palette aus, Graph aus — der Trace
        // muss das Inline-Material der Instanz liefern, und die
        // G-Buffer-Prognose die Oktaeder-Werte des Maschen-Pfads.
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let insts = [inst()];
        let args = solo_args(&geo, 1);
        let mut frame = VisFrame::new(64, 64);
        resolve(&cam(), &geo, &keys, &insts, &[0], &args, &mut frame).expect("resolve");
        let records = [VisMaterial::from_instance(&insts[0])];
        let mut audit = FetchAudit::default();
        let t = fetch(
            &cam(),
            &geo,
            &keys,
            &insts,
            &[0],
            &args,
            &records,
            None,
            &frame,
            32,
            32,
            None,
            &mut audit,
        )
        .expect("fetch")
        .expect("bedeckt");
        assert_eq!(t.albedo, [0.5, 0.25, 0.75]);
        assert_eq!(t.metallic, 0.0);
        assert_eq!(t.roughness, 0.4);
        assert_eq!(t.material_id, 255.0 / 255.0);
        // UV ist konstant ueber der ganzen Karte (Summe der Gewichte
        // traegt Rundung — mit Margin pruefen).
        for (&got, &want) in t.uv.iter().zip([0.37, 0.73].iter()) {
            assert!((got - want).abs() < 1e-6, "uv={got} erwartet {want}");
        }
        // Normale exakt (0,0,1): alle Pool-Normalen sind gleich, die
        // Normierung macht die Summen-Rundung zunichte.
        assert_eq!(t.normal, [0.0, 0.0, 1.0]);
        assert_eq!(audit, FetchAudit::default());
        let gb = predict_gbuffer(&t);
        // gb0 = Albedo + Metallic; gb1 = Oktaeder (0,0,1) = (128,128)
        // + Roughness + ID; gb2 = Velocity 0.
        assert_eq!(gb[0], [128, 64, 191, 0]);
        assert_eq!(gb[1], [128, 128, 102, 255]);
        assert_eq!(gb[2], [0, 0, 0, 0]);
    }

    #[test]
    fn palette_schaltet_pro_instanz() {
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let insts = [inst()];
        let args = solo_args(&geo, 1);
        let mut frame = VisFrame::new(64, 64);
        resolve(&cam(), &geo, &keys, &insts, &[0], &args, &mut frame).expect("resolve");
        let arr = TextureArray::solid(&[[255, 0, 0, 255], [0, 0, 255, 255]], 8, 8);
        let mut rec = VisMaterial::from_instance(&insts[0]);
        rec.base_layer = 1; // Schicht 1: Blau
        let mut audit = FetchAudit::default();
        let t = fetch(
            &cam(),
            &geo,
            &keys,
            &insts,
            &[0],
            &args,
            &[rec],
            Some(&arr),
            &frame,
            32,
            32,
            None,
            &mut audit,
        )
        .expect("fetch")
        .expect("bedeckt");
        // uv = (0.37, 0.73) auf 8er-Ebene: Texel (2.96→2, 5.84→5) —
        // fern von Grenzen; die Schicht faerbt das Albedo.
        assert!((t.uv_q[0] - 0.37).abs() < 1e-6);
        assert_eq!(t.tex[2], 1.0);
        assert!((t.albedo[2] - 0.75).abs() < 1e-6);
        assert_eq!(t.albedo[0], 0.0);
        assert_eq!(audit, FetchAudit::default());
    }

    #[test]
    fn graph_mischt_durch_den_abruf() {
        // Derselbe Rahmen, zweimal abgerufen: mix 0 haelt das Record-
        // Material, mix 1 laesst das Graph-Programm durch.
        let m = card();
        let geo = crate::meshlet::build(&[&m]);
        let keys = build_keys(&geo).expect("Schluessel");
        let insts = [inst()];
        let args = solo_args(&geo, 1);
        let mut frame = VisFrame::new(64, 64);
        resolve(&cam(), &geo, &keys, &insts, &[0], &args, &mut frame).expect("resolve");
        let g = GraphOut {
            basis: [0.2, 0.4, 0.6, 1.0],
            metallisch: 0.9,
            rauh: 0.1,
        };
        let mut rec = VisMaterial::from_instance(&insts[0]);
        let mut audit = FetchAudit::default();
        for (mix, want) in [(0.0, [0.5, 0.25, 0.75]), (1.0, [0.2, 0.4, 0.6])] {
            rec.graph_mix = mix;
            let t = fetch(
                &cam(),
                &geo,
                &keys,
                &insts,
                &[0],
                &args,
                &[rec],
                None,
                &frame,
                32,
                32,
                Some(g),
                &mut audit,
            )
            .expect("fetch")
            .expect("bedeckt");
            for (got, w) in t.albedo.iter().zip(want.iter()) {
                assert!((got - w).abs() < 1e-6, "mix={mix}: {got} != {w}");
            }
            let mwant = if mix == 0.0 { 0.0 } else { 0.9 };
            let rwant = if mix == 0.0 { 0.4 } else { 0.1 };
            assert!((t.metallic - mwant).abs() < 1e-6);
            assert!((t.roughness - rwant).abs() < 1e-6);
        }
        assert_eq!(audit, FetchAudit::default());
    }

    #[test]
    fn satz_liest_und_schreibt() {
        let row = VisArgRow {
            index_count: 36,
            instance_count: 3,
            first_index: 12,
            base_vertex: 0,
            first_instance: 44,
        };
        let b = arg_row_bytes(&row);
        assert_eq!(arg_row(&b, 0), Some(row));
        assert_eq!(arg_row(&b, 1), None);
        assert_eq!(arg_row(&[0u8; 19], 0), None);
    }
}
