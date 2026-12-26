//! HTTP-Transport (M11 Box AG): der erste echte Provider-Anschluss.
//!
//! Bewusst **nur Standard-Bibliothek** (ADR-0004 — kein Phone-Home durch
//! fremde HTTP-Lasten): `std::net::TcpStream` spricht HTTP/1.1 direkt,
//! `serde_json` liegt ohnehin im Baum. Ziel sind lokale Endpunkte —
//! Ollama, llama.cpp `llama-server`, jeder OpenAI-kompatible Proxy.
//!
//! Ehrliche Grenzen, dokumentiert statt heimlich:
//! - **Nur `http://`.** TLS über Std nicht möglich; `https://` wird mit
//!   klarer Meldung abgelehnt (ein lokaler Proxy kann übersetzen).
//! - **Kein Streaming.** Antworten mit `Transfer-Encoding: chunked`
//!   werden abgelehnt; beide Zielserver antworten auf non-streaming
//!   Anfragen mit einem Rutsch (`stream: false`, Ollama-Vorgabe hier).
//! - **Anthropic/MCP-Bridge** haben noch keinen Transport —
//!   [`ProviderError::Unsupported`], nicht Schweigen.

use crate::provider::{
    AiProvider, AssistantTurn, ChatMessage, ChatRequest, ProviderConfig, ProviderError,
    ProviderKind, ToolCall,
};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Netzzeitraume: lokale Endpunkte antworten schnell; ein Haenger darf
/// einen Agenten-Lauf nicht ewig blockieren.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Ein HTTP-Endpunkt aus `base_url` plus Pfadanhaengling.
#[derive(Debug)]
struct Endpunkt {
    host: String,
    port: u16,
    path: String,
}

/// `http://host[:port][/pfad]` zerlegen. Nur http — siehe Modulgrenze.
fn parse_http(base: &str, anhang: &str) -> Result<Endpunkt, ProviderError> {
    let rest = base.strip_prefix("http://").ok_or_else(|| {
        ProviderError::Unsupported(
            "nur http://-Endpunkte (TLS braucht einen lokalen Proxy) — bekommen: '{base}'"
                .to_string(),
        )
    })?;
    let (autoritaet, pfad) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if autoritaet.is_empty() {
        return Err(ProviderError::Protocol(format!(
            "base_url '{base}' hat keinen Host"
        )));
    }
    // IPv6 in Klammern: [::1]:11434
    let (host, port) = if let Some(klammer) = autoritaet.rfind(']') {
        let h = &autoritaet[1..klammer];
        match autoritaet[klammer + 1..].strip_prefix(':') {
            Some(p) => (
                h.to_string(),
                p.parse()
                    .map_err(|_| ProviderError::Protocol(format!("Hafen '{p}' keine Zahl")))?,
            ),
            None => (h.to_string(), 80),
        }
    } else {
        match autoritaet.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse()
                    .map_err(|_| ProviderError::Protocol(format!("Hafen '{p}' keine Zahl")))?,
            ),
            None => (autoritaet.to_string(), 80),
        }
    };
    Ok(Endpunkt {
        host,
        port,
        path: format!("{pfad}{anhang}"),
    })
}

/// Der Transport-Anbieter: Konfiguration wie im Fenster gesetzt,
/// Schluessel spaetthaft aus der Umgebung (nie im Dokument).
pub struct HttpProvider {
    config: ProviderConfig,
    timeout: Duration,
}

impl HttpProvider {
    pub fn new(config: ProviderConfig) -> Self {
        Self {
            config,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Ein POST mit JSON-Leib, Antwort als (status, header, body).
    /// HTTP/1.1-POST mit rohem Antwortkörper (Bytes bleiben Bytes —
    /// WAV-Antworten vertragen kein UTF-8). post() ist der Verlust-
    /// vorlese dazu.
    fn post_raw(
        &self,
        url: &Endpunkt,
        leib: &Value,
        extra_header: &[String],
    ) -> Result<(u16, String, Vec<u8>), ProviderError> {
        let json_leib = serde_json::to_string(leib)
            .map_err(|e| ProviderError::Protocol(format!("Anfrage nicht serialisierbar: {e}")))?;
        self.post_leib_raw(url, "application/json", json_leib.as_bytes(), extra_header)
    }

    /// POST mit rohem Leib beliebigen Content-Typs — die
    /// Mikrofon-Box braucht so multipart/form-data für die
    /// Spracherkennung. Bytes bleiben Bytes.
    fn post_leib_raw(
        &self,
        url: &Endpunkt,
        content_typ: &str,
        leib: &[u8],
        extra_header: &[String],
    ) -> Result<(u16, String, Vec<u8>), ProviderError> {
        let host_kopf = if url.port == 80 {
            url.host.clone()
        } else {
            format!("{}:{}", url.host, url.port)
        };
        let mut anfrage = format!(
            "POST {} HTTP/1.1\r\nHost: {host_kopf}\r\nContent-Type: {content_typ}\r\n\
             Content-Length: {}\r\nConnection: close\r\n",
            url.path,
            leib.len()
        );
        for h in extra_header {
            anfrage.push_str(h);
            anfrage.push_str("\r\n");
        }
        anfrage.push_str("\r\n");

        let adresse = (url.host.as_str(), url.port);
        let mut strom = TcpStream::connect(adresse)
            .map_err(|e| ProviderError::Transport(format!("{host_kopf}: {e}")))?;
        strom
            .set_read_timeout(Some(self.timeout))
            .map_err(|e| ProviderError::Transport(format!("Lesezeit: {e}")))?;
        strom
            .set_write_timeout(Some(self.timeout))
            .map_err(|e| ProviderError::Transport(format!("Schreibzeit: {e}")))?;
        strom
            .write_all(anfrage.as_bytes())
            .and_then(|_| strom.write_all(leib))
            .map_err(|e| ProviderError::Transport(format!("Senden: {e}")))?;
        let mut roh = Vec::new();
        strom
            .read_to_end(&mut roh)
            .map_err(|e| ProviderError::Transport(format!("Empfang: {e}")))?;
        let trenner = roh
            .windows(4)
            .position(|f| f == b"\r\n\r\n")
            .ok_or_else(|| ProviderError::Protocol("Antwort ohne Kopfende".to_string()))?;
        let kopf = String::from_utf8_lossy(&roh[..trenner]).to_lowercase();
        let status = kopf
            .lines()
            .next()
            .and_then(|zeile| zeile.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| {
                ProviderError::Protocol(format!(
                    "kein Status in: '{}'",
                    kopf.lines().next().unwrap_or("")
                ))
            })?;
        Ok((status, kopf, roh[trenner + 4..].to_vec()))
    }

    fn post(
        &self,
        url: &Endpunkt,
        leib: &Value,
        extra_header: &[String],
    ) -> Result<(u16, String, String), ProviderError> {
        let (status, kopf, korper) = self.post_raw(url, leib, extra_header)?;
        Ok((status, kopf, String::from_utf8_lossy(&korper).into_owned()))
    }

    /// Sprachausgabe (M11 KI-Stimmen-Box): TTS-Anfrage an den
    /// OpenAI-kompatiblen Endpunkt (`/v1/audio/speech`) — Modell, Text
    /// und Zielstimme rein, rohe WAV-Bytes raus. Das Format versteht
    /// der Transport bewusst nicht (decode_pcm auf Audio-Seite), nur
    /// die Schranken: http-Endpunkt von Menschenhand (ADR-0004), kein
    /// Chunked, ehrliche Höchstmengen.
    pub fn sprachausgabe(&self, text: &str, stimme: &str) -> Result<Vec<u8>, ProviderError> {
        if text.trim().is_empty() {
            return Err(ProviderError::Protocol("leerer Text".into()));
        }
        if !self.config.ist_openai_kompatibel() {
            return Err(ProviderError::Unsupported(
                "Sprachausgabe liegt am OpenAI-kompatiblen Endpunkt (/v1/audio/speech)".into(),
            ));
        }
        let url = parse_http(&self.config.base_url, "/v1/audio/speech")?;
        let leib = json!({
            "model": self.config.model,
            "input": text,
            "voice": stimme,
            "response_format": "wav",
        });
        let mut header = Vec::new();
        if let Some(schluessel) = self.config.api_key() {
            header.push(format!("Authorization: Bearer {schluessel}"));
        }
        let (status, kopf, wellen) = self.post_raw(&url, &leib, &header)?;
        let knapp = String::from_utf8_lossy(&wellen[..wellen.len().min(512)]).into_owned();
        Self::pruefe_kopf(&kopf, status, &knapp)?;
        if wellen.is_empty() {
            return Err(ProviderError::Protocol("leere Wellenantwort".into()));
        }
        if wellen.len() > 32 * 1024 * 1024 {
            return Err(ProviderError::Protocol("Wellenantwort über 32 MiB".into()));
        }
        Ok(wellen)
    }

    /// Spracherkennung (M11 Mikrofon-Box): WAV rein, erkannten Text
    /// raus — `/v1/audio/transcriptions` als multipart/form-data,
    /// dieselben Schranken wie die Sprachausgabe: http-Endpunkt von
    /// Menschenhand (ADR-0004), kein Chunked, ehrliche Höchstengen.
    /// `modell` leer → Modellname des Providers.
    pub fn transkription(&self, wellen: &[u8], modell: &str) -> Result<String, ProviderError> {
        if wellen.is_empty() {
            return Err(ProviderError::Protocol("leere Wellen".into()));
        }
        if wellen.len() > 32 * 1024 * 1024 {
            return Err(ProviderError::Protocol("Wellensendung über 32 MiB".into()));
        }
        if !self.config.ist_openai_kompatibel() {
            return Err(ProviderError::Unsupported(
                "Spracherkennung liegt am OpenAI-kompatiblen Endpunkt (/v1/audio/transcriptions)"
                    .into(),
            ));
        }
        let url = parse_http(&self.config.base_url, "/v1/audio/transcriptions")?;
        let modell_wahl = if modell.trim().is_empty() {
            self.config.model.as_str()
        } else {
            modell.trim()
        };
        let leib = Self::multipart_leib(wellen, modell_wahl);
        let mut header = Vec::new();
        if let Some(schluessel) = self.config.api_key() {
            header.push(format!("Authorization: Bearer {schluessel}"));
        }
        let (status, kopf, korper) = self.post_leib_raw(
            &url,
            "multipart/form-data; boundary=re-mikrofon",
            &leib,
            &header,
        )?;
        let knapp = String::from_utf8_lossy(&korper[..korper.len().min(512)]).into_owned();
        Self::pruefe_kopf(&kopf, status, &knapp)?;
        let wert: Value = serde_json::from_slice(&korper)
            .map_err(|e| ProviderError::Protocol(format!("Transkript-Antwort kein JSON: {e}")))?;
        Ok(wert
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim()
            .to_string())
    }

    /// multipart/form-data-Leib für die Spracherkennung: WAV als
    /// „file“-Teil, Modellname als „model“-Teil. Die Grenze ist
    /// fest — sie steht wörtlich im Content-Type-Kopf.
    fn multipart_leib(wellen: &[u8], modell: &str) -> Vec<u8> {
        const GRENZE: &str = "re-mikrofon";
        let mut b = Vec::with_capacity(wellen.len() + 256);
        b.extend_from_slice(
            format!(
                "--{GRENZE}\r\nContent-Disposition: form-data; name=\"file\"; \
                 filename=\"aufnahme.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        b.extend_from_slice(wellen);
        b.extend_from_slice(
            format!(
                "\r\n--{GRENZE}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n\
                 {modell}\r\n--{GRENZE}--\r\n"
            )
            .as_bytes(),
        );
        b
    }

    /// Header-Pruefung: chunked ist ehrlich unerwuenscht (kein Streaming).
    fn pruefe_kopf(kopf: &str, status: u16, body: &str) -> Result<(), ProviderError> {
        if kopf.contains("transfer-encoding: chunked") {
            return Err(ProviderError::Unsupported(
                "chunked-Antworten (Streaming) werden nicht unterstuetzt".to_string(),
            ));
        }
        match status {
            200..=299 => Ok(()),
            401 | 403 => Err(ProviderError::Auth(format!(
                "HTTP {status}: {}",
                body.chars().take(240).collect::<String>()
            ))),
            s => Err(ProviderError::Transport(format!(
                "HTTP {s}: {}",
                body.chars().take(240).collect::<String>()
            ))),
        }
    }

    /// Wire-Format OpenAI-kompatibel (auch llama.cpp `llama-server`).
    fn nachricht_oai(m: &ChatMessage) -> Value {
        let rolle = match m.role {
            crate::provider::Role::System => "system",
            crate::provider::Role::User => "user",
            crate::provider::Role::Assistant => "assistant",
            crate::provider::Role::Tool => "tool",
        };
        let mut v = json!({ "role": rolle, "content": m.content });
        if let Some(id) = &m.tool_call_id {
            v["tool_call_id"] = json!(id);
        }
        v
    }

    /// Werkzeug-Schema — M1-Format unveraendert durchgereicht (der Kern
    /// beschreibt seine Parameter mit `typ`/`felder`; eine Normalize-
    /// rung auf striktes JSON-Schema steht offen, siehe ToolSpec-Doku).
    fn werkzeuge(req: &ChatRequest) -> Value {
        json!(req
            .tools
            .iter()
            .map(|t| json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.params,
                }
            }))
            .collect::<Vec<_>>())
    }

    /// Argumente aus beiden Welten: OpenAI liefert JSON als String,
    /// Ollama als Objekt — beides wird anerkennend gelesen.
    fn argumente(w: &Value) -> Result<Value, ProviderError> {
        match w {
            Value::Null => Ok(json!({})),
            Value::String(s) if s.trim().is_empty() => Ok(json!({})),
            Value::String(s) => serde_json::from_str(s)
                .map_err(|e| ProviderError::Protocol(format!("Werkzeug-Argumente: {e}"))),
            other => Ok(other.clone()),
        }
    }

    fn aufrufe_oai(message: &Value) -> Result<Vec<ToolCall>, ProviderError> {
        let mut aus = Vec::new();
        if let Some(liste) = message["tool_calls"].as_array() {
            for c in liste {
                aus.push(ToolCall {
                    call_id: c["id"].as_str().unwrap_or_default().to_string(),
                    name: c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    args: Self::argumente(&c["function"]["arguments"])?,
                });
            }
        }
        Ok(aus)
    }

    fn drehe(text: String, calls: Vec<ToolCall>) -> AssistantTurn {
        match (text.is_empty(), calls.is_empty()) {
            (_, true) => AssistantTurn::Text(text),
            (true, _) => AssistantTurn::Calls(calls),
            (false, false) => AssistantTurn::Both { text, calls },
        }
    }
}

impl AiProvider for HttpProvider {
    fn kind(&self) -> ProviderKind {
        self.config.kind
    }

    fn complete(&mut self, req: &ChatRequest) -> Result<AssistantTurn, ProviderError> {
        match self.config.kind {
            ProviderKind::Ollama => {
                let url = parse_http(&self.config.base_url, "/api/chat")?;
                let leib = json!({
                    "model": self.config.model,
                    "messages": req.messages.iter().map(Self::nachricht_oai).collect::<Vec<_>>(),
                    "tools": Self::werkzeuge(req),
                    "stream": false,
                });
                let (status, kopf, body) = self.post(&url, &leib, &[])?;
                Self::pruefe_kopf(&kopf, status, &body)?;
                let v: Value = serde_json::from_str(&body)
                    .map_err(|e| ProviderError::Protocol(format!("Ollama-Antwort: {e}")))?;
                let text = v["message"]["content"].as_str().unwrap_or("").to_string();
                let calls = Self::aufrufe_oai(&v["message"])?;
                Ok(Self::drehe(text, calls))
            }
            ProviderKind::LlamaCpp | ProviderKind::OpenAiCompatible | ProviderKind::System => {
                // Ross' `System`-Provider dockt an exakt diesen OpenAI-kompatiblen
                // Endpunkt (`/v1/chat/completions`), nur ohne Key: `api_key()` ist
                // bei `system()` immer `None`, darum bleibt der Header weg —
                // Andocken ≠ Rechte (docs/ross-docking.md, §22).
                let url = parse_http(&self.config.base_url, "/v1/chat/completions")?;
                let leib = json!({
                    "model": self.config.model,
                    "messages": req.messages.iter().map(Self::nachricht_oai).collect::<Vec<_>>(),
                    "tools": Self::werkzeuge(req),
                });
                let mut header = Vec::new();
                if let Some(schluessel) = self.config.api_key() {
                    header.push(format!("Authorization: Bearer {schluessel}"));
                }
                let (status, kopf, body) = self.post(&url, &leib, &header)?;
                Self::pruefe_kopf(&kopf, status, &body)?;
                let v: Value = serde_json::from_str(&body)
                    .map_err(|e| ProviderError::Protocol(format!("OpenAI-Antwort: {e}")))?;
                let message = &v["choices"][0]["message"];
                let text = message["content"].as_str().unwrap_or("").to_string();
                let calls = Self::aufrufe_oai(message)?;
                Ok(Self::drehe(text, calls))
            }
            ProviderKind::Anthropic => Err(ProviderError::Unsupported(
                "Anthropic-Transport noch nicht verlegt (Box AG deckt http-Klassiker ab)".into(),
            )),
            ProviderKind::McpBridge => Err(ProviderError::Unsupported(
                "die MCP-Bridge ist eine Gegenstelle, kein HTTP-Provider".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_zerlegung_mit_hafen_und_pfad() {
        let e = parse_http("http://localhost:11434", "/api/chat").unwrap();
        assert_eq!(
            (e.host.as_str(), e.port, e.path.as_str()),
            ("localhost", 11434, "/api/chat")
        );
        let e = parse_http("http://host.example/modellpfad", "/v1/chat/completions").unwrap();
        assert_eq!(
            (e.host.as_str(), e.port, e.path.as_str()),
            ("host.example", 80, "/modellpfad/v1/chat/completions")
        );
        let e = parse_http("http://[::1]:8080", "/x").unwrap();
        assert_eq!(
            (e.host.as_str(), e.port, e.path.as_str()),
            ("::1", 8080, "/x")
        );
        assert!(matches!(
            parse_http("http://host:abc", "/x"),
            Err(ProviderError::Protocol(_))
        ));
    }

    #[test]
    fn https_und_anthropic_verweigern_ehrlich() {
        let err = parse_http("https://api.anthropic.com", "/v1/messages").unwrap_err();
        assert!(matches!(err, ProviderError::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("TLS"));
        let cfg = ProviderConfig::anthropic("claude");
        let mut anbieter = HttpProvider::new(cfg);
        assert!(matches!(
            anbieter.complete(&ChatRequest::default()),
            Err(ProviderError::Unsupported(_))
        ));
    }

    #[test]
    fn system_andockt_am_openai_pfad_ohne_key() {
        let cfg = ProviderConfig {
            kind: ProviderKind::System,
            base_url: "http://127.0.0.1:1/v1".into(),
            model: "system".into(),
            api_key_env: None,
        };
        assert!(cfg.ist_openai_kompatibel());
        assert_eq!(
            cfg.api_key(),
            None,
            "der System-Provider traegt nie einen Key"
        );

        // Chat landet im OpenAI-Zweig (parse_http auf /v1/chat/completions),
        // nicht bei "kein Transport dafuer". Gepinnt ueber die HTTPS-Absage,
        // die nur der parse_http-Zweig bringt — darum ohne jeden Netzaufbau.
        let sicher = ProviderConfig {
            base_url: "https://ross.invalid/v1".into(),
            ..cfg.clone()
        };
        let err = HttpProvider::new(sicher.clone())
            .complete(&ChatRequest::default())
            .unwrap_err();
        assert!(err.to_string().contains("http://"), "{err}");

        // Sprache andockt an denselben Endpunkt (Ross-Spec §22.3): das Kind
        // passiert die Pforte — die Absage kommt von TLS, nie von "audio/speech".
        let err = HttpProvider::new(sicher.clone())
            .sprachausgabe("hallo", "mann")
            .unwrap_err();
        assert!(err.to_string().contains("http://"), "{err}");
        let err = HttpProvider::new(sicher)
            .transkription(b"RIFF", "whisper")
            .unwrap_err();
        assert!(err.to_string().contains("http://"), "{err}");
    }

    #[test]
    fn chunked_antwort_wird_abgelehnt() {
        let err = HttpProvider::pruefe_kopf("transfer-encoding: chunked", 200, "x").unwrap_err();
        assert!(matches!(err, ProviderError::Unsupported(_)));
        let err = HttpProvider::pruefe_kopf("x", 401, "nein").unwrap_err();
        assert!(matches!(err, ProviderError::Auth(_)));
        let err = HttpProvider::pruefe_kopf("x", 500, "kaputt").unwrap_err();
        assert!(matches!(err, ProviderError::Transport(_)));
    }

    #[test]
    fn argumente_aus_beiden_welten() {
        assert_eq!(HttpProvider::argumente(&Value::Null).unwrap(), json!({}));
        assert_eq!(HttpProvider::argumente(&json!("")).unwrap(), json!({}));
        assert_eq!(
            HttpProvider::argumente(&json!("{\"a\":1}")).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            HttpProvider::argumente(&json!({"a": 1})).unwrap(),
            json!({"a": 1})
        );
        assert!(matches!(
            HttpProvider::argumente(&json!("{kaputt")),
            Err(ProviderError::Protocol(_))
        ));
    }

    fn probe(text: &str, mit_call: bool) -> AssistantTurn {
        let mut calls = Vec::new();
        if mit_call {
            calls.push(ToolCall {
                call_id: "c".into(),
                name: "n".into(),
                args: json!({}),
            });
        }
        HttpProvider::drehe(text.to_string(), calls)
    }

    #[test]
    fn drehe_waehlt_die_richtige_kurve() {
        assert!(matches!(probe("hallo", false), AssistantTurn::Text(_)));
        assert!(matches!(probe("", true), AssistantTurn::Calls(_)));
        assert!(matches!(probe("kurz", true), AssistantTurn::Both { .. }));
    }

    #[test]
    fn sprachausgabe_verweigert_ehrlich_ohne_netzkontakt() {
        let offen = ProviderConfig {
            kind: ProviderKind::OpenAiCompatible,
            base_url: "http://127.0.0.1:1/v1".into(),
            model: "tts".into(),
            api_key_env: None,
        };
        // Leerer Text: Absage, ehe ein Socket entsteht.
        let e = HttpProvider::new(offen.clone())
            .sprachausgabe("   ", "mann")
            .expect_err("leerer Text darf kein Netz sehen");
        assert!(e.to_string().contains("leerer"), "{e}");
        // Ollama hat keinen Sprach-Endpunkt — klare Absage.
        let ollama = ProviderConfig {
            kind: ProviderKind::Ollama,
            ..offen.clone()
        };
        let e = HttpProvider::new(ollama)
            .sprachausgabe("hallo", "frau")
            .expect_err("Ollama spricht nicht");
        assert!(e.to_string().contains("audio/speech"), "{e}");
        // HTTPS: ehrliche TLS-Absage (ADR-0004: nur http von Menschenhand).
        let sicher = ProviderConfig {
            base_url: "https://cloud.example/v1".into(),
            ..offen
        };
        let e = HttpProvider::new(sicher)
            .sprachausgabe("hallo", "frau")
            .expect_err("TLS ist hier nichts");
        assert!(e.to_string().contains("http://"), "{e}");
    }

    #[test]
    fn transkription_verweigert_ehrlich_ohne_netzkontakt() {
        let offen = ProviderConfig {
            kind: ProviderKind::OpenAiCompatible,
            base_url: "http://127.0.0.1:1/v1".into(),
            model: "whisper".into(),
            api_key_env: None,
        };
        // Leere Wellen: Absage, ehe ein Socket entsteht.
        let e = HttpProvider::new(offen.clone())
            .transkription(&[], "whisper")
            .expect_err("leere Wellen dürfen kein Netz sehen");
        assert!(e.to_string().contains("leere"), "{e}");
        // Ollama hat keinen Erkennungs-Endpunkt — klare Absage.
        let ollama = ProviderConfig {
            kind: ProviderKind::Ollama,
            ..offen.clone()
        };
        let e = HttpProvider::new(ollama)
            .transkription(b"RIFF", "whisper")
            .expect_err("Ollama hört nicht");
        assert!(e.to_string().contains("transcriptions"), "{e}");
        // HTTPS: ehrliche TLS-Absage (ADR-0004: nur http von Menschenhand).
        let sicher = ProviderConfig {
            base_url: "https://cloud.example/v1".into(),
            ..offen
        };
        let e = HttpProvider::new(sicher)
            .transkription(b"RIFF", "")
            .expect_err("TLS ist hier nichts");
        assert!(e.to_string().contains("http://"), "{e}");
    }

    #[test]
    fn multipart_leib_traegt_datei_und_modell() {
        let wav = b"RIFF\x04\x00\x00\x00WAVE";
        let leib = HttpProvider::multipart_leib(wav, "whisper-large");
        let text = String::from_utf8_lossy(&leib).into_owned();
        assert!(
            text.contains("name=\"file\"; filename=\"aufnahme.wav\""),
            "{text}"
        );
        assert!(text.contains("name=\"model\""), "{text}");
        assert!(text.contains("whisper-large"), "{text}");
        assert!(text.contains("RIFF"), "Wellen fehlen im Leib");
        // Die feste Grenze eröffnet und beschließt den Leib.
        assert!(text.starts_with("--re-mikrofon\r\n"), "{text}");
        assert!(text.ends_with("--re-mikrofon--\r\n"), "{text}");
    }
}
