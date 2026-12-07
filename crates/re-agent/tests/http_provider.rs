//! Beweis fuer M11 Box AG: der HTTP-Transport spricht mit echten
//! Wire-Formaten — gegen einen Mock-Server aus der Standardbibliothek.
//!
//! Kein Phone-Home: der Server lauscht nur auf 127.0.0.1 und
//! verabschiedet sich nach der letzten Antwort. Die Runde durch
//! `run_agent` zeigt die ganze Kette: Provider antwortet, die Registry
//! fuehrt das Werkzeug aus (Telemetrie zaehlt mit), der Lauf endet.

use re_agent::http::HttpProvider;
use re_agent::AiProvider;
use re_agent::{
    run_agent, AllowAll, CapabilityRegistry, ChatMessage, ChatRequest, ProviderConfig, ToolSpec,
};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;

/// Mock-Server: liefert die gegebenen JSON-Leiber, einer pro Anfrage.
/// Liest Header bis `\r\n\r\n` plus Content-Length — wie ein echter
/// Server, damit die Anfrageform (POST, Kopfzeilen, Leib) mitgeprueft
/// wird. Gibt den Hafen zurueck.
fn mock_server(antworten: Vec<String>) -> u16 {
    mock_server_mit_kontrolle(antworten, Vec::new())
}

/// Wie `mock_server`, protokolliert aber die Anfragekoepfe (fuer
/// Behauptungen uber Authorization-/Pfadzeilen).
fn mock_server_mit_kontrolle(antworten: Vec<String>, erwartet: Vec<String>) -> u16 {
    let lauscher = TcpListener::bind("127.0.0.1:0").expect("localhost-Hafen");
    let port = lauscher.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for leib in antworten {
            let (mut strom, _) = lauscher.accept().expect("Anfrage");
            // Kopf lesen, dann genau Content-Length Bytes — kein
            // read_to_string (das waebe auf EOF warten, derClient
            // wartet auf die Antwort: Verklemmung).
            let mut kopf = Vec::new();
            let mut byte = [0u8; 1];
            let mut fenster: Vec<u8> = Vec::new();
            while fenster.windows(4).all(|f| f != b"\r\n\r\n") {
                if strom.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                fenster.push(byte[0]);
            }
            kopf.extend_from_slice(&fenster);
            let kopftext = String::from_utf8_lossy(&kopf).into_owned();
            let laenge: usize = kopftext
                .lines()
                .find_map(|z| {
                    z.to_lowercase()
                        .strip_prefix("content-length:")
                        .map(|r| r.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0);
            // anfrage_leib, nicht leib — der Schleifenvariablenname
            // (Antwortleib) darf hier nicht ueberschattet werden.
            let mut anfrage_leib = vec![0u8; laenge];
            strom.read_exact(&mut anfrage_leib).ok();
            let gesamt = format!("{kopftext}{}", String::from_utf8_lossy(&anfrage_leib));
            // Erwartungen abgleichen — sonst ehrlich still hier; der
            // Test prueft die Kontrolleueber die Antwortinhalte.
            for brocken in &erwartet {
                if !gesamt.contains(brocken) {
                    let _ =
                        strom.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
                    panic!("Anfrage fehlt: {brocken}");
                }
            }
            let antwort = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{leib}",
                leib.len()
            );
            let _ = strom.write_all(antwort.as_bytes());
        }
    });
    port
}

#[test]
fn openai_runde_durch_den_ganzen_loop() {
    let erste = json!({"choices": [{"message": {"content": "", "tool_calls": [
        {"id": "c1", "function": {"name": "ping", "arguments": "{}"}}
    ]}}]})
    .to_string();
    let zweite = json!({"choices": [{"message": {"content": "Fertig."}}]}).to_string();
    let port = mock_server(vec![erste, zweite]);

    let mut reg = CapabilityRegistry::new();
    reg.register(ToolSpec::simple("ping", "antwortet pong"), |_| {
        Ok(json!("pong"))
    });
    let cfg = ProviderConfig::openai_compatible(
        format!("http://127.0.0.1:{port}"),
        "testmodell",
        "RE_AG_TEST_SCHLUESSEL",
    );
    let mut anbieter = HttpProvider::new(cfg);
    let mut req = ChatRequest {
        messages: vec![ChatMessage::user("pinge einmal")],
        ..Default::default()
    };
    let aus = run_agent(&mut anbieter, &reg, &mut req, &mut AllowAll, 4).expect("Lauf");
    assert_eq!(aus, "Fertig.");
    // Pfad und Modell sind echt durch die Leitung gegangen — die
    // Werkzeugrunde steht in der Telemetrie.
    let bericht = reg.usage().report();
    assert_eq!(bericht["provider"]["aufrufe"], json!(2), "zwei Runden");
    assert_eq!(bericht["tool"]["aufrufe"], json!(1), "ein ping");
    // Die Tool-Antwort wurde als Role::Tool nachgeliefert.
    assert!(req
        .messages
        .iter()
        .any(|m| m.content.contains("pong") && m.tool_call_id.as_deref() == Some("c1")));
}

#[test]
fn ollama_format_mit_string_argumenten() {
    // Ollama /api/chat: message.tool_calls, arguments als Objekt.
    let antwort = json!({"message": {"content": "", "tool_calls": [
        {"function": {"name": "add", "arguments": {"a": 2, "b": 40}}}
    ]}})
    .to_string();
    let port = mock_server(vec![antwort]);
    let cfg = ProviderConfig::ollama("testmodell");
    // Basis auf den Mock umbiegen (Ollama-Fabrik zeigt auf :11434).
    let cfg = ProviderConfig {
        base_url: format!("http://127.0.0.1:{port}"),
        ..cfg
    };
    let mut anbieter = HttpProvider::new(cfg);
    let req = ChatRequest {
        messages: vec![ChatMessage::user("2+40?")],
        ..Default::default()
    };
    // Erste Runde liefert den Call, zweite Runde (nach Tool-Antwort)
    // muss antworten — der Mock hat nur einen Leib, die zweite Anfrage
    // bleibt offen und scheitert als Transportfehler. Deshalb nur die
    // erste Runde direkt durch complete pruefen.
    let turn = anbieter.complete(&req).expect("erste Runde");
    assert_eq!(turn.calls().len(), 1);
    assert_eq!(turn.calls()[0].name, "add");
    assert_eq!(turn.calls()[0].args, json!({"a": 2, "b": 40}));
    assert_eq!(turn.calls()[0].call_id, "", "Ollama laesst die id weg");
}

#[test]
fn schluessel_und_pfadzeile_erreichen_den_server() {
    // Sicher: die Variable wird nur in diesem Test gesetzt; die
    // Mock-Antwort enthaelt nur Text, der Loop endet nach Runde 1.
    std::env::set_var("RE_AG_TEST_SCHLUESSEL", "geheim123");
    let antwort = json!({"choices": [{"message": {"content": "Hallo."}}]}).to_string();
    let port = mock_server_mit_kontrolle(
        vec![antwort],
        vec![
            "POST /v1/chat/completions".into(),
            "Authorization: Bearer geheim123".into(),
            "\"model\":\"testmodell\"".into(),
        ],
    );
    let cfg = ProviderConfig::openai_compatible(
        format!("http://127.0.0.1:{port}"),
        "testmodell",
        "RE_AG_TEST_SCHLUESSEL",
    );
    let mut anbieter = HttpProvider::new(cfg);
    let req = ChatRequest {
        messages: vec![ChatMessage::user("hi")],
        ..Default::default()
    };
    let turn = anbieter.complete(&req).expect("eine Runde");
    assert_eq!(turn.text(), "Hallo.");
    std::env::remove_var("RE_AG_TEST_SCHLUESSEL");
}

#[test]
fn unerreichter_endpunkt_ist_ein_transportfehler() {
    // Hafen 1 nimmt niemand an — Verbindung abgelehnt, ehrlich gemeldet.
    let cfg = ProviderConfig::openai_compatible("http://127.0.0.1:1", "m", "RE_AG_UNNOTWENDIG");
    let mut anbieter = HttpProvider::new(cfg).with_timeout(std::time::Duration::from_secs(2));
    let fehler = anbieter.complete(&ChatRequest::default()).unwrap_err();
    assert!(
        matches!(fehler, re_agent::provider::ProviderError::Transport(_)),
        "{fehler}"
    );
}
