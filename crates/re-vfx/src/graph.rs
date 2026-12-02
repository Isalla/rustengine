//! Effekt-Graph (Box C): Knoten und Pins als speicherbares Dokument.
//!
//! Der Graph ist bewusst nur Daten (Serde): Knoten mit frei wählbaren
//! Ids, Kanten von Ausgabe-Pin zu Eingabe-Pin. Der Editor (eigene
//! Roadmap-Zeile) malt und bearbeitet diese Struktur; die Simulation
//! bekommt sie nie direkt — sie bekommt das Ergebnis von
//! [`FxGraph::compile`], eine lineare [`Module`]-Kette.
//!
//! Parität: Was kompiliert wird, hängt nur an der Kantenfolge, nicht
//! an der Speicherreihenfolge der Knoten — dasselbe Kantengerüst liefert
//! immer dieselbe Kette, bit für bit. Der Compiler prüft die Regeln,
//! die die Kette schon immer hatte (genau ein Emitter), und die neuen:
//!
//! * jeder Knoten hat höchstens einen Ausgang und höchstens einen Zulauf
//!   (kein Verzweigen, kein Mischen),
//! * keine Selbstschleife, kein Zyklus, kein verwaister Knoten,
//! * keine doppelten Ids, keine Kanten ins Leere,
//! * Kurvenzüge streng monoton nach `t` sortiert.

use serde::{Deserialize, Serialize};

use crate::chain::Module;

/// Ein Knoten: Id und das Modul, das er formt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub module: Module,
}

/// Eine Kante: Ausgabe-Pin von `from` → Eingabe-Pin von `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub from: u32,
    pub to: u32,
}

/// Das Dokument: Knotenliste + Kantengerüst, Reihenfolge gleichgültig.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FxGraph {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
}

/// Warum ein Graph nicht kompiliert.
#[derive(Clone, Debug, PartialEq)]
pub enum GraphError {
    KeinEmitter,
    MehrereEmittenten,
    DoppelteId(u32),
    UnbekannterKnoten(u32),
    Selbstschleife(u32),
    Verzweigung { von: u32 },
    Zulauf { knoten: u32 },
    Zyklus,
    Verwaist(Vec<u32>),
    UngueltigeKurve { knoten: u32 },
}

impl core::fmt::Display for GraphError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            GraphError::KeinEmitter => write!(f, "kein Emitter-Knoten"),
            GraphError::MehrereEmittenten => write!(f, "mehrere Emitter-Knoten"),
            GraphError::DoppelteId(id) => write!(f, "doppelte Knoten-Id {id}"),
            GraphError::UnbekannterKnoten(id) => {
                write!(f, "Kante zeigt auf unbekannten Knoten {id}")
            }
            GraphError::Selbstschleife(id) => write!(f, "Knoten {id} verknüpft sich selbst"),
            GraphError::Verzweigung { von } => write!(f, "Knoten {von} hat mehrere Ausgänge"),
            GraphError::Zulauf { knoten } => write!(f, "Knoten {knoten} hat mehrere Zuläufe"),
            GraphError::Zyklus => write!(f, "Kantengerüst enthält einen Zyklus"),
            GraphError::Verwaist(ids) => write!(f, "verwaiste Knoten: {ids:?}"),
            GraphError::UngueltigeKurve { knoten } => {
                write!(f, "Knoten {knoten} trägt einen unsortierten Kurvenzug")
            }
        }
    }
}

impl std::error::Error for GraphError {}

impl FxGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Knoten anhängen; die Id ist die nächste freie Stelle.
    pub fn add(&mut self, module: Module) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node { id, module });
        id
    }

    /// Pin an Pin knüpfen (Prüfung erst beim Kompilieren).
    pub fn link(&mut self, from: u32, to: u32) {
        self.links.push(Link { from, to });
    }

    /// In die lineare Modulkette übersetzen — Kante für Kante vom
    /// Emitter aus, also kantentreu und unabhängig von der
    /// Speicherreihenfolge. Fehler lassen die Welt unverändert; die
    /// zurückgegebene Kette ist genau dann identisch, wenn das
    /// Gerüst identisch ist.
    pub fn compile(&self) -> Result<Vec<Module>, GraphError> {
        // Ids eindeutig?
        let mut ids: Vec<u32> = self.nodes.iter().map(|n| n.id).collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(GraphError::DoppelteId(w[0]));
        }

        // Genau ein Emitter.
        let emitter: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| matches!(n.module, Module::Emit(_)))
            .map(|n| n.id)
            .collect();
        match emitter.len() {
            0 => return Err(GraphError::KeinEmitter),
            1 => {}
            _ => return Err(GraphError::MehrereEmittenten),
        }

        // Endpunkte bekannt, keine Selbstschleife, Grad höchstens eins.
        for l in &self.links {
            if !self.nodes.iter().any(|n| n.id == l.from)
                || !self.nodes.iter().any(|n| n.id == l.to)
            {
                return Err(GraphError::UnbekannterKnoten(
                    if self.nodes.iter().any(|n| n.id == l.from) {
                        l.to
                    } else {
                        l.from
                    },
                ));
            }
            if l.from == l.to {
                return Err(GraphError::Selbstschleife(l.from));
            }
        }
        for n in &self.nodes {
            let aus = self.links.iter().filter(|l| l.from == n.id).count();
            let ein = self.links.iter().filter(|l| l.to == n.id).count();
            if aus > 1 {
                return Err(GraphError::Verzweigung { von: n.id });
            }
            if ein > 1 {
                return Err(GraphError::Zulauf { knoten: n.id });
            }
        }

        // Vom Emitter die eindeutige Kette entlanglaufen.
        let mut chain: Vec<Module> = Vec::new();
        let mut besucht: Vec<u32> = Vec::new();
        let mut cur = emitter[0];
        loop {
            if besucht.contains(&cur) {
                return Err(GraphError::Zyklus);
            }
            besucht.push(cur);
            let knoten = self.nodes.iter().find(|n| n.id == cur).expect("bekannt");
            // Kurvenzüge müssen sortiert sein, damit der Auslage-Pass
            // nie auf eine Division durch null läuft.
            match &knoten.module {
                Module::SizeRamp { curve } if !curve.valide() => {
                    return Err(GraphError::UngueltigeKurve { knoten: cur })
                }
                Module::ColorRamp { ramp } if !ramp.valide() => {
                    return Err(GraphError::UngueltigeKurve { knoten: cur })
                }
                _ => {}
            }
            chain.push(knoten.module.clone());
            match self.links.iter().find(|l| l.from == cur) {
                Some(l) => cur = l.to,
                None => break,
            }
        }

        // Alles erreicht?
        let mut verwaist: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| !besucht.contains(&n.id))
            .map(|n| n.id)
            .collect();
        if !verwaist.is_empty() {
            verwaist.sort_unstable();
            return Err(GraphError::Verwaist(verwaist));
        }
        Ok(chain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::Emitter;
    use crate::curve::{ColorKey, ColorRamp, Curve, Key};

    fn brunnen() -> Module {
        Module::Emit(Emitter::default())
    }

    #[test]
    fn kantentreue_kette_unabhaengig_von_der_speicherfolge() {
        // Knoten absichtlich rückwärts abgelegt; die Kanten bestimmen.
        let mut g = FxGraph::new();
        let grav = g.add(Module::Gravity {
            g: [0.0, -9.81, 0.0],
        });
        let emit = g.add(brunnen());
        let dreh = g.add(Module::Swirl { per_step: 0.1 });
        g.link(emit, dreh);
        g.link(dreh, grav);
        let chain = g.compile().expect("kompiliert");
        assert!(matches!(chain[0], Module::Emit(_)));
        assert!(matches!(chain[1], Module::Swirl { .. }));
        assert!(matches!(chain[2], Module::Gravity { .. }));
        assert_eq!(chain.len(), 3);
    }

    #[test]
    fn einzelner_emitter_ohne_kanten_reicht() {
        let mut g = FxGraph::new();
        g.add(brunnen());
        let chain = g.compile().expect("kompiliert");
        assert_eq!(chain.len(), 1);
    }

    #[test]
    fn regelbrueche_werden_erkannt() {
        // Kein Emitter.
        let leer = FxGraph {
            nodes: vec![Node {
                id: 0,
                module: Module::Drag { per_step: 0.1 },
            }],
            links: vec![],
        };
        assert_eq!(leer.compile(), Err(GraphError::KeinEmitter));

        // Mehrere Emittenten.
        let mut zwei = FxGraph::new();
        zwei.add(brunnen());
        zwei.add(brunnen());
        assert_eq!(zwei.compile(), Err(GraphError::MehrereEmittenten));

        // Verzweigung.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        let a = g.add(Module::Drag { per_step: 0.1 });
        let b = g.add(Module::Gravity { g: [0.0, 0.0, 0.0] });
        g.link(e, a);
        g.link(e, b);
        assert_eq!(g.compile(), Err(GraphError::Verzweigung { von: e }));

        // Zulauf.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        let a = g.add(Module::Drag { per_step: 0.1 });
        let b = g.add(Module::Gravity { g: [0.0, 0.0, 0.0] });
        g.link(e, a);
        g.link(b, a);
        g.link(a, b); // b erreicht? a→ fehlt: a hat keinen Ausgang, b hat 2 Zuläufe
        assert_eq!(g.compile(), Err(GraphError::Zulauf { knoten: a }));

        // Zyklus.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        let a = g.add(Module::Drag { per_step: 0.1 });
        g.link(e, a);
        g.link(a, e);
        assert_eq!(g.compile(), Err(GraphError::Zyklus));

        // Selbstschleife.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        g.link(e, e);
        assert_eq!(g.compile(), Err(GraphError::Selbstschleife(e)));

        // Verwaist.
        let mut g = FxGraph::new();
        g.add(brunnen());
        g.add(Module::Drag { per_step: 0.1 });
        g.add(Module::Gravity { g: [0.0, 1.0, 0.0] });
        assert_eq!(g.compile(), Err(GraphError::Verwaist(vec![1, 2])));

        // Unbekannte Id in einer Kante.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        g.link(e, 42);
        assert_eq!(g.compile(), Err(GraphError::UnbekannterKnoten(42)));

        // Doppelte Id (von Hand gesetzt).
        let doppel = FxGraph {
            nodes: vec![
                Node {
                    id: 7,
                    module: brunnen(),
                },
                Node {
                    id: 7,
                    module: Module::Drag { per_step: 0.1 },
                },
            ],
            links: vec![],
        };
        assert_eq!(doppel.compile(), Err(GraphError::DoppelteId(7)));

        // Unsortierter Kurvenzug.
        let mut g = FxGraph::new();
        let e = g.add(brunnen());
        let k = g.add(Module::SizeRamp {
            curve: Curve {
                keys: vec![Key { t: 1.0, value: 1.0 }, Key { t: 0.0, value: 2.0 }],
            },
        });
        g.link(e, k);
        assert_eq!(g.compile(), Err(GraphError::UngueltigeKurve { knoten: k }));
    }

    #[test]
    fn json_roundtrip_ist_verlustfrei() {
        let mut g = FxGraph::new();
        let e = g.add(Module::Emit(Emitter {
            origin: [1.0, 2.0, 3.0],
            axis: [0.0, 1.0, 0.0],
            spread: 0.5,
            speed: [1.0, 2.0],
            life: [0.5, 1.5],
            rate: 60.0,
            burst: 8,
        }));
        let r = g.add(Module::ColorRamp {
            ramp: ColorRamp {
                keys: vec![
                    ColorKey {
                        t: 0.0,
                        color: [1.0, 0.6, 0.1, 1.0],
                    },
                    ColorKey {
                        t: 0.55,
                        color: [0.9, 0.1, 0.05, 0.8],
                    },
                    ColorKey {
                        t: 1.0,
                        color: [0.05, 0.05, 0.1, 0.0],
                    },
                ],
            },
        });
        let s = g.add(Module::SizeRamp {
            curve: Curve {
                keys: vec![
                    Key { t: 0.0, value: 0.4 },
                    Key {
                        t: 1.0,
                        value: 0.01,
                    },
                ],
            },
        });
        g.link(e, r);
        g.link(r, s);
        let text = serde_json::to_string(&g).expect("JSON");
        let zurueck: FxGraph = serde_json::from_str(&text).expect("zurück");
        assert_eq!(zurueck, g);
        assert_eq!(zurueck.compile().expect("kompiliert").len(), 3);
    }

    #[test]
    fn graph_und_handkette_sind_bitgleich() {
        use crate::sim::FxWorld;
        let mut g = FxGraph::new();
        let e = g.add(Module::Emit(Emitter {
            rate: 80.0,
            burst: 10,
            life: [0.8, 1.6],
            speed: [1.0, 2.0],
            spread: 0.8,
            ..Emitter::default()
        }));
        let kette = [
            Module::Gravity {
                g: [0.0, -5.0, 0.0],
            },
            Module::Drag { per_step: 0.02 },
            Module::Swirl { per_step: 0.05 },
            Module::ColorRamp {
                ramp: ColorRamp::lerp2([1.0, 0.7, 0.2, 1.0], [0.4, 0.0, 0.0, 0.0]),
            },
            Module::SizeRamp {
                curve: Curve::lerp2(0.35, 0.02),
            },
        ];
        for m in &kette {
            let id = g.add(m.clone());
            let letzter = g.links.last().map(|l| l.to).unwrap_or(e);
            if id != letzter {
                g.link(letzter, id);
            }
        }
        let hand = std::iter::once(Module::Emit(Emitter {
            rate: 80.0,
            burst: 10,
            life: [0.8, 1.6],
            speed: [1.0, 2.0],
            spread: 0.8,
            ..Emitter::default()
        }))
        .chain(kette.iter().cloned())
        .collect::<Vec<_>>();

        let mut welta = FxWorld::new(crate::sim::FxCfg::default());
        let mut weltb = FxWorld::new(crate::sim::FxCfg::default());
        welta.play_graph(&g).expect("Graph startet");
        weltb.play(hand);
        for _ in 0..80 {
            welta.step(1.0 / 60.0);
            weltb.step(1.0 / 60.0);
        }
        assert_eq!(
            welta.charge_bytes(),
            weltb.charge_bytes(),
            "Graph-Kompilat muss bitgleich zur Handkette sein"
        );
    }
}
