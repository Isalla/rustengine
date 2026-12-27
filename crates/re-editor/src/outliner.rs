//! Outliner & Inspector über dem ECS (M4b).
//!
//! Der Outliner listet Entities und ihre Components; der Inspector liest
//! und schreibt Component-Felder als JSON. Weil `re-ecs` generisch und
//! typgelöscht arbeitet, führt der [`ComponentRegistry`] die Typen, die
//! inspizierbar sein sollen (mit Name, Serialisierung und Schreiben).

use std::any::TypeId;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_ecs::Entity;
use re_ecs::World;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Editor-spezifische Component: Anzeigename einer Entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Name {
    pub value: String,
}

impl Name {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }
}

/// Editor-spezifische Component: Sichtbarkeit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visible {
    pub value: bool,
}

impl Default for Visible {
    fn default() -> Self {
        Self { value: true }
    }
}

/// Typgelöschter Zugriff auf eine Component.
type ListFn = Box<dyn Fn(&World) -> Vec<Entity> + Send + Sync>;
type ToJsonFn = Box<dyn Fn(&World, Entity) -> Option<Value> + Send + Sync>;
type FromJsonFn = Box<dyn Fn(&mut World, Entity, Value) -> Result<(), String> + Send + Sync>;
type RemoveFn = Box<dyn Fn(&mut World, Entity) -> bool + Send + Sync>;
type DefaultFn = Box<dyn Fn(&mut World, Entity) + Send + Sync>;

struct ComponentEntry {
    type_id: TypeId,
    type_name: &'static str,
    list_entities: ListFn,
    to_json: ToJsonFn,
    from_json: FromJsonFn,
    remove: RemoveFn,
    /// Nur gesetzt, wenn der Typ eine Vorgabe (`Default`) hat — dann kann
    /// `ecs.component.add` die Component ohne payload anlegen.
    make_default: Option<DefaultFn>,
}

/// Registry der inspizierbaren Components. Wird einmal aufgebaut und
/// mit der ECS-Welt geteilt.
pub struct ComponentRegistry {
    entries: BTreeMap<String, ComponentEntry>,
}

impl ComponentRegistry {
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Eintrag für einen inspizierbaren Typen bauen (typgelöschte Closuren).
    /// `make_default` ist nur für Typen mit `Default` gesetzt.
    fn eintrag<T>(name: &'static str, make_default: Option<DefaultFn>) -> ComponentEntry
    where
        T: re_ecs::Component
            + Clone
            + Serialize
            + for<'de> Deserialize<'de>
            + Send
            + Sync
            + 'static,
    {
        ComponentEntry {
            type_id: TypeId::of::<T>(),
            type_name: name,
            list_entities: Box::new(|w: &World| {
                w.entities()
                    .into_iter()
                    .filter(|e| w.has::<T>(*e))
                    .collect()
            }),
            to_json: Box::new(|w: &World, e: Entity| {
                w.get::<T>(e)
                    .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
            }),
            from_json: Box::new(|w: &mut World, e: Entity, v: Value| {
                let c: T = serde_json::from_value(v).map_err(|e| e.to_string())?;
                w.insert(e, c);
                Ok(())
            }),
            remove: Box::new(|w: &mut World, e: Entity| w.remove::<T>(e).is_some()),
            make_default,
        }
    }

    /// Einen inspizierbaren Typen registrieren (ohne Vorgabe zum Anlegen).
    pub fn register<T>(&mut self, name: &'static str)
    where
        T: re_ecs::Component
            + Clone
            + Serialize
            + for<'de> Deserialize<'de>
            + Send
            + Sync
            + 'static,
    {
        self.entries
            .insert(name.to_string(), Self::eintrag::<T>(name, None));
    }

    /// Einen inspizierbaren Typen mit Vorgabe registrieren: zusätzlich zu
    /// `register` kann `ecs.component.add` die Component ohne payload als
    /// `Default` an einer vorhandenen Entity anlegen.
    pub fn register_standard<T>(&mut self, name: &'static str)
    where
        T: re_ecs::Component
            + Clone
            + Default
            + Serialize
            + for<'de> Deserialize<'de>
            + Send
            + Sync
            + 'static,
    {
        let standard: DefaultFn = Box::new(|w: &mut World, e: Entity| {
            w.insert(e, T::default());
        });
        self.entries
            .insert(name.to_string(), Self::eintrag::<T>(name, Some(standard)));
    }

    pub fn type_names(&self) -> Vec<&'static str> {
        self.entries.values().map(|e| e.type_name).collect()
    }

    pub fn has_type(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn entities_with(&self, world: &World, name: &str) -> Option<Vec<Entity>> {
        self.entries.get(name).map(|e| (e.list_entities)(world))
    }

    pub fn to_json(&self, world: &World, name: &str, entity: Entity) -> Option<Value> {
        self.entries
            .get(name)
            .and_then(|e| (e.to_json)(world, entity))
    }

    pub fn from_json(
        &self,
        world: &mut World,
        name: &str,
        entity: Entity,
        value: Value,
    ) -> Result<(), String> {
        match self.entries.get(name) {
            Some(e) => (e.from_json)(world, entity, value),
            None => Err(format!("unbekannte Component: {name}")),
        }
    }

    /// Eine Component von einer Entity entfernen. Fehler, wenn der Typ
    /// unbekannt ist oder die Entity die Component nicht trug.
    pub fn remove(&self, world: &mut World, name: &str, entity: Entity) -> Result<(), String> {
        let e = self
            .entries
            .get(name)
            .ok_or_else(|| format!("unbekannte Component: {name}"))?;
        if (e.remove)(world, entity) {
            Ok(())
        } else {
            Err(format!(
                "keine Component '{name}' an Entity {}",
                entity.index()
            ))
        }
    }

    /// Eine Component als Vorgabe an eine Entity anlegen. Für Typen ohne
    /// `Default` verweist sie auf `ecs.entity.set` (das volle `wert` braucht).
    pub fn insert_default(
        &self,
        world: &mut World,
        name: &str,
        entity: Entity,
    ) -> Result<(), String> {
        let e = self
            .entries
            .get(name)
            .ok_or_else(|| format!("unbekannte Component: {name}"))?;
        match &e.make_default {
            Some(f) => {
                f(world, entity);
                Ok(())
            }
            None => Err(format!(
                "Component '{name}' hat keine Vorgabe — nutze ecs.entity.set mit 'wert'"
            )),
        }
    }

    /// Vorgabe-Wert eines Component-Typs als JSON (Kiste UE3: die
    /// Reset-Pfeile im Inspektor fragen hier nach, ohne die echte Welt
    /// anzufassen — erzeugt wird auf einer Kratz-Entity in einer
    /// Wegwerf-Welt). `None` für Typen ohne `Default`.
    pub fn default_json(&self, name: &str) -> Option<Value> {
        let e = self.entries.get(name)?;
        let make = e.make_default.as_ref()?;
        let mut w = World::new();
        let ent = w.spawn();
        make(&mut w, ent);
        (e.to_json)(&w, ent)
    }

    pub fn type_of(&self, type_id: TypeId) -> Option<&'static str> {
        self.entries
            .values()
            .find(|e| e.type_id == type_id)
            .map(|e| e.type_name)
    }
}

impl Default for ComponentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// ── Shared handles ────────────────────────────────────────────────────
pub type SharedWorld = Arc<Mutex<World>>;
pub type SharedRegistry = Arc<ComponentRegistry>;

fn lock_world(w: &SharedWorld) -> Result<MutexGuard<'_, World>, String> {
    w.lock().map_err(|_| "ECS-Sperre vergiftet".to_string())
}

// ── Outliner ──────────────────────────────────────────────────────────
pub struct Outliner {
    pub world: SharedWorld,
    pub registry: SharedRegistry,
}

impl Outliner {
    pub fn new(world: SharedWorld, registry: SharedRegistry) -> Self {
        Self { world, registry }
    }

    pub fn entity_count(&self) -> usize {
        self.world.lock().map(|w| w.len()).unwrap_or(0)
    }

    pub fn entities(&self) -> Vec<Entity> {
        self.world.lock().map(|w| w.entities()).unwrap_or_default()
    }

    pub fn components_of(&self, entity: Entity) -> Vec<&'static str> {
        let reg = &*self.registry;
        let w = match self.world.lock() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        reg.type_names()
            .into_iter()
            .filter(|n| {
                reg.entities_with(&w, n)
                    .map(|v| v.contains(&entity))
                    .unwrap_or(false)
            })
            .collect()
    }
}

// ── Capabilities ──────────────────────────────────────────────────────
pub fn register_outliner_tools(
    reg: &mut CapabilityRegistry,
    world: SharedWorld,
    registry: SharedRegistry,
) {
    {
        let w = world.clone();
        reg.register(
            ToolSpec::simple("ecs.entities", "Alle Entities auflisten"),
            move |_| {
                let guard = lock_world(&w)?;
                let entities: Vec<u32> = guard.entities().iter().map(|e| e.index()).collect();
                Ok(json!({ "entities": entities, "anzahl": entities.len() }))
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new(
                "ecs.entity.components",
                "Component-Typen einer Entity",
                json!({ "typ": "object", "felder": { "entity": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("entity")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'entity' fehlt")? as u32;
                let guard = lock_world(&w)?;
                // Entity über den Index suchen (Generation ist dem JSON nicht zu entnehmen).
                let ent = guard
                    .entities()
                    .into_iter()
                    .find(|e| e.index() == id)
                    .ok_or("Entity nicht gefunden")?;
                let comps = r
                    .type_names()
                    .into_iter()
                    .filter(|n| {
                        r.entities_with(&guard, n)
                            .map(|v| v.contains(&ent))
                            .unwrap_or(false)
                    })
                    .collect::<Vec<_>>();
                Ok(json!({ "entity": id, "components": comps }))
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new("ecs.entity.get", "Component einer Entity als JSON", json!({ "typ": "object", "felder": { "entity": { "typ": "integer" }, "component": { "typ": "string" } } })),
            move |args| {
                let id = args.get("entity").and_then(|v| v.as_u64()).ok_or("Parameter 'entity' fehlt")? as u32;
                let comp = args.get("component").and_then(|v| v.as_str()).ok_or("Parameter 'component' fehlt")?;
                let guard = lock_world(&w)?;
                let ent = guard.entities().into_iter().find(|e| e.index() == id).ok_or("Entity nicht gefunden")?;
                match r.to_json(&guard, comp, ent) {
                    Some(v) => Ok(json!({ "entity": id, "component": comp, "wert": v })),
                    None => Err(format!("keine Component '{comp}' an Entity {id}")),
                }
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new("ecs.entity.set", "Component-Felder einer Entity setzen", json!({ "typ": "object", "felder": { "entity": { "typ": "integer" }, "component": { "typ": "string" }, "wert": { "typ": "object" } } })),
            move |args| {
                let id = args.get("entity").and_then(|v| v.as_u64()).ok_or("Parameter 'entity' fehlt")? as u32;
                let comp = args.get("component").and_then(|v| v.as_str()).ok_or("Parameter 'component' fehlt")?;
                let val = args.get("wert").cloned().ok_or("Parameter 'wert' fehlt")?;
                let mut guard = lock_world(&w)?;
                let ent = guard.entities().into_iter().find(|e| e.index() == id).ok_or("Entity nicht gefunden")?;
                r.from_json(&mut guard, comp, ent, val)?;
                Ok(json!({ "ok": true }))
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new(
                "ecs.query",
                "Alle Entities, die eine Component eines Typs tragen",
                json!({ "typ": "object", "felder": { "component": { "typ": "string" } } }),
            ),
            move |args| {
                let comp = args
                    .get("component")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'component' fehlt")?;
                let guard = lock_world(&w)?;
                let found = r
                    .entities_with(&guard, comp)
                    .ok_or_else(|| format!("unbekannte Component: {comp}"))?;
                let entities: Vec<u32> = found.iter().map(|e| e.index()).collect();
                Ok(json!({ "component": comp, "entities": entities, "anzahl": entities.len() }))
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new(
                "ecs.component.add",
                "Component als Vorgabe an eine vorhandene Entity anlegen",
                json!({ "typ": "object", "felder": { "entity": { "typ": "integer" }, "component": { "typ": "string" } } }),
            ),
            move |args| {
                let id = args
                    .get("entity")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'entity' fehlt")? as u32;
                let comp = args
                    .get("component")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'component' fehlt")?;
                let mut guard = lock_world(&w)?;
                let ent = guard
                    .entities()
                    .into_iter()
                    .find(|e| e.index() == id)
                    .ok_or("Entity nicht gefunden")?;
                r.insert_default(&mut guard, comp, ent)?;
                Ok(json!({ "ok": true, "entity": id, "component": comp }))
            },
        );
    }
    {
        let w = world.clone();
        let r = registry.clone();
        reg.register(
            ToolSpec::new(
                "ecs.component.remove",
                "Component von einer Entity entfernen",
                json!({ "typ": "object", "felder": { "entity": { "typ": "integer" }, "component": { "typ": "string" } } }),
            ),
            move |args| {
                let id = args
                    .get("entity")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'entity' fehlt")? as u32;
                let comp = args
                    .get("component")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'component' fehlt")?;
                let mut guard = lock_world(&w)?;
                let ent = guard
                    .entities()
                    .into_iter()
                    .find(|e| e.index() == id)
                    .ok_or("Entity nicht gefunden")?;
                r.remove(&mut guard, comp, ent)?;
                Ok(json!({ "ok": true, "entity": id, "component": comp }))
            },
        );
    }
    {
        let r = registry.clone();
        reg.register(
            ToolSpec::new(
                "ecs.component.default",
                "Vorgabe-Wert eines Component-Typs als JSON (Reset-Ziel fuer den Inspektor)",
                json!({ "typ": "object", "felder": { "component": { "typ": "string" } } }),
            ),
            move |args| {
                let comp = args
                    .get("component")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'component' fehlt")?;
                if !r.has_type(comp) {
                    return Err(format!("unbekannte Component: {comp}"));
                }
                r.default_json(comp)
                    .map(|v| json!({ "component": comp, "wert": v }))
                    .ok_or_else(|| {
                        format!(
                            "Component '{comp}' hat keine Vorgabe: nutze ecs.entity.set mit 'wert'"
                        )
                    })
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::CapabilityRegistry;
    use re_core::transform::Transform;
    use serde_json::json;

    fn world_with_entities() -> (SharedWorld, SharedRegistry) {
        let mut w = World::new();
        let e1 = w.spawn();
        w.insert(e1, Transform::default());
        w.insert(e1, Name::new("Player"));
        let e2 = w.spawn();
        w.insert(
            e2,
            Transform {
                translation: [1.0, 2.0, 3.0],
                ..Default::default()
            },
        );
        let mut reg = ComponentRegistry::new();
        reg.register_standard::<Transform>("Transform");
        reg.register::<Name>("Name");
        reg.register_standard::<Visible>("Visible");
        (Arc::new(Mutex::new(w)), Arc::new(reg))
    }

    #[test]
    fn entities_und_components() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        let list = reg.call("ecs.entities", json!({})).unwrap();
        assert_eq!(list["anzahl"], json!(2));
        let comps = reg
            .call("ecs.entity.components", json!({ "entity": 0 }))
            .unwrap();
        assert!(comps["components"]
            .as_array()
            .unwrap()
            .contains(&json!("Transform")));
        assert!(comps["components"]
            .as_array()
            .unwrap()
            .contains(&json!("Name")));
    }

    #[test]
    fn component_default_liefert_vorgabe_ohne_die_welt_anzufassen() {
        // Kiste UE3: Die Reset-Pfeile des Inspektors fragen die Vorgabe
        // über diese Tür ab — die echte Welt bleibt dabei unbetroffen.
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        let out = reg
            .call("ecs.component.default", json!({ "component": "Transform" }))
            .unwrap();
        assert_eq!(out["wert"]["translation"], json!([0.0, 0.0, 0.0]));
        assert_eq!(out["wert"]["scale"], json!([1.0, 1.0, 1.0]));
        let tf = reg
            .call(
                "ecs.entity.get",
                json!({ "entity": 1, "component": "Transform" }),
            )
            .unwrap();
        assert_eq!(tf["wert"]["translation"], json!([1.0, 2.0, 3.0]));
        // Typen ohne Vorgabe werden mit Hinweis abgelehnt, unbekannte
        // erst recht.
        let e = reg
            .call("ecs.component.default", json!({ "component": "Name" }))
            .unwrap_err()
            .to_string();
        assert!(e.contains("keine Vorgabe"), "{e}");
        let u = reg
            .call("ecs.component.default", json!({ "component": "Quatsch" }))
            .unwrap_err()
            .to_string();
        assert!(u.contains("unbekannte"), "{u}");
    }

    #[test]
    fn get_und_set_component() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        let got = reg
            .call(
                "ecs.entity.get",
                json!({ "entity": 1, "component": "Transform" }),
            )
            .unwrap();
        assert_eq!(got["wert"]["translation"], json!([1.0, 2.0, 3.0]));
        reg.call("ecs.entity.set", json!({ "entity": 1, "component": "Transform", "wert": { "translation": [9.0, 9.0, 9.0], "rotation": [0.0,0.0,0.0,1.0], "scale": [1.0,1.0,1.0] } })).unwrap();
        let got = reg
            .call(
                "ecs.entity.get",
                json!({ "entity": 1, "component": "Transform" }),
            )
            .unwrap();
        assert_eq!(got["wert"]["translation"], json!([9.0, 9.0, 9.0]));
    }

    #[test]
    fn unbekannte_component_fehler() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        assert!(reg
            .call("ecs.entity.get", json!({ "entity": 0, "component": "Foo" }))
            .is_err());
        assert!(reg
            .call(
                "ecs.entity.set",
                json!({ "entity": 0, "component": "Foo", "wert": {} })
            )
            .is_err());
    }

    #[test]
    fn query_nach_typ() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        // Beide Entities tragen Transform.
        let t = reg
            .call("ecs.query", json!({ "component": "Transform" }))
            .unwrap();
        assert_eq!(t["anzahl"], json!(2));
        // Nur Entity 0 traegt Name.
        let n = reg
            .call("ecs.query", json!({ "component": "Name" }))
            .unwrap();
        assert_eq!(n["entities"], json!([0]));
        // Unbekannter Typ: klare Absage.
        assert!(reg
            .call("ecs.query", json!({ "component": "Foo" }))
            .is_err());
    }

    #[test]
    fn component_anlegen_und_fehlen_der_vorgabe() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        // Entity 0 traegt noch kein Visible — als Vorgabe anlegen.
        reg.call(
            "ecs.component.add",
            json!({ "entity": 0, "component": "Visible" }),
        )
        .unwrap();
        let comps = reg
            .call("ecs.entity.components", json!({ "entity": 0 }))
            .unwrap();
        assert!(comps["components"]
            .as_array()
            .unwrap()
            .contains(&json!("Visible")));
        let q = reg
            .call("ecs.query", json!({ "component": "Visible" }))
            .unwrap();
        assert_eq!(q["entities"], json!([0]));
        // Name hat keine Vorgabe — add sagt ab und verweist auf set.
        assert!(reg
            .call(
                "ecs.component.add",
                json!({ "entity": 0, "component": "Name" })
            )
            .is_err());
    }

    #[test]
    fn component_entfernen() {
        let (w, r) = world_with_entities();
        let mut reg = CapabilityRegistry::new();
        register_outliner_tools(&mut reg, w.clone(), r.clone());
        // Entity 0 traegt Name — entfernen.
        reg.call(
            "ecs.component.remove",
            json!({ "entity": 0, "component": "Name" }),
        )
        .unwrap();
        let comps = reg
            .call("ecs.entity.components", json!({ "entity": 0 }))
            .unwrap();
        assert!(!comps["components"]
            .as_array()
            .unwrap()
            .contains(&json!("Name")));
        // Nochmal entfernen: nichts mehr da — Absage, keine Stille.
        assert!(reg
            .call(
                "ecs.component.remove",
                json!({ "entity": 0, "component": "Name" })
            )
            .is_err());
        // Entity 1 traegt nie Name — entfernen sagt ab.
        assert!(reg
            .call(
                "ecs.component.remove",
                json!({ "entity": 1, "component": "Name" })
            )
            .is_err());
    }
}
