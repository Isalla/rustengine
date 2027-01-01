//! Kiste UE25 — die Streaming-Welt am Editor-Register.
//!
//! Die zwölf `world.*`-Türen (M3) gab es längst: `re_agent` meldet sie für
//! jeden Wirt an, der eine [`WorldSession`] besitzt. Zugegriffen hatte bisher
//! nur das Test-Revers. Das ändert diese Kiste: Der Editor bootet eine eigene
//! Welt-Partition und meldet die bestehenden Türen an — **keine einzige neue
//! Tür wird erfunden**, die zwölf werden von hier aus erst aufrufbar
//! (Register: 398 → 410 Werkzeuge).
//!
//! Weltwahrheit ist derselbe Grund wie im Viewport: Jede Zelle trägt in ihrer
//! Payload die Mittenhöhe aus `re_world::relief::hoehe` — gefolgt vom
//! gestellten Weltgleichklang-Samen. Kehrt ein Projekt den Samen um, kehren
//! die gestreamten Zellen mit. Geladen wird deterministisch und sofort (kein
//! Thread, keine Latenz): Was sich gegenüber der Datei-Pipeline ändert, ist
//! die Beschaffung, nicht das Budget-, Prioritäts- und LRU-Regelwerk des
//! Streamers — dasselbe Muster wie `pcg.stream` (Kiste UE12), nur als
//! dauerhafte Sitzung statt als Wegwerf-Marsch.

use std::sync::{Arc, Mutex};

use glam::Vec2;
use re_agent::{register_world_tools, SharedWorld, WorldSession};
use re_world::{
    CellKey, CellSource, ClipmapConfig, LoadError, PartitionConfig, PollResult, StreamConfig,
    TierPolicy, WorldPartition,
};

/// Kantenlänge einer Zelle der feinsten Ebene, in Metern
/// (docs/architecture.md §5: typisch 64–256 m; 64 ist auch der Wert,
/// mit dem die Revers der Streaming-Tests rechnen).
pub const BASIS_ZELLE: f64 = 64.0;
/// Bytes je Boden-Zelle: ein 64×64-Feld f32-Höhen — was der Renderer auf
/// der GPU trüge. Nur für die Budget-Rechnung des Streamers.
pub const ZELLEN_BYTES: u64 = 64 * 64 * 4;

/// Was eine gestreamte Boden-Zelle trägt: ihre Mitte in Weltkoordinaten
/// und die Bodenhöhe dort.
#[derive(Clone, Copy, Debug)]
pub struct ReliefZelle {
    /// X-Koordinate des Zellenmittelpunkts, Meter.
    pub x: f64,
    /// Z-Koordinate des Zellenmittelpunkts, Meter.
    pub z: f64,
    /// Bodenhöhe in der Mitte (aus `re_world::relief`, aktueller Same).
    pub hoehe: f64,
}

/// Boden-Quelle: deterministisch, ohne Thread — die Höhe rechnet das
/// `poll` unmittelbar aus der Relief-Funktion. Der Streamer sieht jede
/// angeforderte Zelle im selben Drive als fertig (Latenz null).
#[derive(Debug, Clone, Copy)]
pub struct ReliefQuelle {
    /// Kantenlänge der feinsten Zelle; je Ebene verdoppelt sie sich.
    basis: f64,
}

impl ReliefQuelle {
    /// Eine Quelle über der gegebenen Feinst-Kantenlänge.
    pub fn neu(basis: f64) -> Self {
        Self { basis }
    }

    /// Zellenmitte in Weltmetern (ebenenbewusst: gröbere Ebenen tragen
    /// größere Quadrate, ihre Mitten liegen entsprechend feiner Rasterung
    /// im selben Weltgrund).
    fn mittelpunkt(&self, zelle: &CellKey) -> (f64, f64) {
        let kante = self.basis * (1u32 << zelle.level) as f64;
        (
            (zelle.x as f64 + 0.5) * kante,
            (zelle.y as f64 + 0.5) * kante,
        )
    }
}

impl CellSource for ReliefQuelle {
    type Payload = ReliefZelle;

    fn start(&mut self, _zelle: CellKey, _now: f64) -> Result<(), LoadError> {
        Ok(())
    }

    fn poll(&mut self, zelle: CellKey, _now: f64) -> PollResult<ReliefZelle> {
        let (x, z) = self.mittelpunkt(&zelle);
        PollResult::Ready {
            payload: ReliefZelle {
                x,
                z,
                hoehe: re_world::relief::hoehe(x, z),
            },
            bytes: ZELLEN_BYTES,
        }
    }
}

/// Die Editier-Welt-Sitzung: drei Ebenen im Radius von zwei Zellen — von
/// 64 m feinster Kante bis 256 m Quadrat in der Ferne; das Budget von
/// 8 MiB hält 128 Boden-Zellen resident. Der Kamera-Anker startet im
/// Ursprung, `world.camera.set` und `world.tick` schieben ihn weiter.
pub fn sitzung() -> SharedWorld<ReliefQuelle> {
    let partition = WorldPartition::new(
        PartitionConfig {
            clipmap: ClipmapConfig {
                base_cell: BASIS_ZELLE,
                radius: 2,
                levels: 3,
            },
            stream: StreamConfig {
                budget_bytes: 8 * 1024 * 1024,
                max_inflight: 64,
            },
            tiers: TierPolicy::default(),
            tiers_adaptive: false,
        },
        ReliefQuelle::neu(BASIS_ZELLE),
    );
    Arc::new(Mutex::new(WorldSession::new(partition, Vec2::ZERO)))
}

/// Meldet die zwölf `world.*`-Türen an die Registry des Bootes, über eine
/// frische Sitzung. Der Editor erfindet keine Tür — er greift auf die
/// bestehende Anmeldung `re_agent::register_world_tools` zurück.
pub fn anmelden(reg: &mut re_agent::CapabilityRegistry) {
    register_world_tools(reg, sitzung());
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::capability::CapabilityRegistry;
    use serde_json::json;

    fn tafel() -> CapabilityRegistry {
        let mut reg = CapabilityRegistry::new();
        anmelden(&mut reg);
        reg
    }

    /// Eine Zelle trägt exakt die Reliefwahrheit ihres Mittelpunkts —
    /// derselbe Grund, den der Viewport zeichnet.
    #[test]
    fn zellen_tragen_die_reliefwahrheit() {
        re_world::relief::setze_weltgleich(0);
        let mut quelle = ReliefQuelle::neu(BASIS_ZELLE);
        let zelle = CellKey::new(0, 3, -2);
        let (x, z) = quelle.mittelpunkt(&zelle);
        assert!((x - 224.0).abs() < 1e-9, "X-Mitte: {x}");
        assert!((z + 96.0).abs() < 1e-9, "Z-Mitte: {z}");
        let erwartet = re_world::relief::hoehe(x, z);
        match quelle.poll(zelle, 0.0) {
            PollResult::Ready { payload, bytes } => {
                assert_eq!(payload.x, x);
                assert_eq!(payload.z, z);
                assert_eq!(payload.hoehe, erwartet);
                assert_eq!(bytes, ZELLEN_BYTES);
            }
            _ => panic!("Boden-Zelle lädt sofort"),
        }
    }

    /// Über die Türen: Ticks machen Zellen resident (starten im einen
    /// Rahmen, landen im nächsten — dieselbe Pipeline wie die Datei-
    /// quelle), Instanzen wandern durch spawn, move und remove — die
    /// Welt antwortet aus einer Wahrheit.
    #[test]
    fn tueren_treiben_die_sitzung() {
        let reg = tafel();
        let vor = reg.call("world.stats", json!({})).unwrap();
        assert_eq!(vor["instanzen"], json!(0));
        reg.call("world.tick", json!({ "dt": 0.25 })).unwrap();
        let zweiter = reg.call("world.tick", json!({ "dt": 0.25 })).unwrap();
        assert!(zweiter["geladen"].as_u64().unwrap() > 0, "{zweiter}");
        let id = reg
            .call("world.instance.spawn", json!({ "x": 10.0, "z": -5.0 }))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        reg.call(
            "world.instance.move",
            json!({ "id": id, "x": 20.0, "z": 5.0 }),
        )
        .unwrap();
        assert_eq!(
            reg.call("world.instances.list", json!({})).unwrap()["instanzen"][0]["x"],
            json!(20.0)
        );
        reg.call("world.instance.remove", json!({ "id": id }))
            .unwrap();
        assert_eq!(
            reg.call("world.instances.list", json!({})).unwrap()["anzahl"],
            json!(0)
        );
    }
}
