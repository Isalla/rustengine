# Einleitung

RE ist eine Open-Source-Spiel-Engine: Runtime und Editor sind in Rust
geschrieben, Dienste und Werkzeuge (Server, Buildfarmen, Launcher) in
Go. Eine Codebasis zielt auf PC und Web, Konsolen-Backends lassen sich
privat anbinden. Das Rendering läuft auf [wgpu](https://wgpu.rs) aus
einer einzigen WGSL-Shader-Quelle.

## Stand der Engine

**Phase 1 — die Engine-Ära (M1–M15) — schloss im Dezember 2026:**
Datenmodell, Streaming, Render-Pipeline V2, GI und Path-Tracing, der
Medien-Stack, die Online-Seite, der KI-native Editor, prozedurale
Welten, Wasser (Flüsse, FFT-Meer, Brandung, schwimmende Körper) und
Kino. Eine vollständige Sicherheits- und Bug-Phase beschloss die Ära
— 14 geführte Funde, 13 mit Regressionstests gefixt, 1 außerhalb der
Trägermatrix — und der Wasser-Stack samt Härtung ging als Tag
**v0.3.0** raus. **Phase 2 — die Inhalts-Ära (M16–M30)** beginnt mit
dem Startkasten und schließt mit der Demo-Tour als Finale (M28); die
lebende Checkliste ist die
[Roadmap](https://github.com/Isalla/rustengine/blob/main/docs/roadmap.de.md).

## Das Leitfeature

Alles an dieser Engine baut auf einem Ziel: **Die Kamera fällt aus der
Strategie-Draufsicht in die Ego-Perspektive einer Einheit — mitten im
Flug, ohne Ladebildschirm und ohne Schnitt — und übergibt dabei die
Steuerung.** Dieselbe Laufzeit bedient danach einen Shooter oder ein
MMO, weil der Runtime selbst keine Spielregeln kennt.

Dieses Ziel formt das Design: Weltdaten streamen kontinuierlich (keine
Szenen-Neuaufbauten), Qualitätsstufen passen sich pro Instanz an, und
die Steuerungs-Übergabe ist eine numerische Blende, kein Levelwechsel.

## Doku in drei Ebenen

| Ebene | Für wen | Wo |
|---|---|---|
| **Dieses Handbuch** | die Engine am Stück lernen | hier |
| **Rustdoc** | exakte API jedes Crates | [`/rustdoc/`](../../rustdoc/) auf dieser Seite |
| **API-Browser im Editor** | stöbern während der Arbeit | noch offen — der letzte gelbe Punkt am Wiki-Meilenstein |

Quelle beider generierter Ebenen ist die Crate-Dokumentation selbst —
jedes öffentliche Element trägt Rustdoc, und die Handbuch-Kapitel
verlinken darin.

## Wie es weitergeht

- Neu im Projekt? [Erste Schritte](./getting-started.md) bauen und
  zeigen den Streaming-Rundflug in wenigen Minuten.
- Design prüfen? [Rundgang durch die Architektur](./architecture.md).
- Spiel- oder Werkzeugcode schreiben? [Die Engine aus Rust
  ansprechen](./rust-api.md).

Der lebende Plan mit jeder Checklisten-Box ist
[docs/roadmap.md](https://github.com/Isalla/rustengine/blob/main/docs/roadmap.de.md).
