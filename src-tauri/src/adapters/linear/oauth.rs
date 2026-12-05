use super::{AuthMode, Identity};
use crate::error::{AppError, AppResult};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const CALLBACK_PORT: u16 = 7810;
const CALLBACK_PATH: &str = "/linear/oauth/callback";
const AUTHORIZE: &str = "https://linear.app/oauth/authorize";
const TOKEN: &str = "https://api.linear.app/oauth/token";
const GRAPHQL: &str = "https://api.linear.app/graphql";

fn redirect_uri() -> String {
    format!("http://localhost:{CALLBACK_PORT}{CALLBACK_PATH}")
}

fn random_value() -> AppResult<String> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::External("Could not generate Linear OAuth challenge".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn authorization_url(client_id: &str, state: &str, verifier: &str) -> Url {
    let mut url = Url::parse(AUTHORIZE).expect("fixed Linear authorize URL");
    let hash = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("redirect_uri", &redirect_uri()),
        ("response_type", "code"),
        ("actor", "app"),
        ("scope", "read,app:assignable"),
        ("state", state),
        ("code_challenge", &URL_SAFE_NO_PAD.encode(hash)),
        ("code_challenge_method", "S256"),
    ]);
    url
}

#[derive(Debug, PartialEq, Eq)]
enum Callback {
    Code(String),
    Denied,
    Invalid,
}

fn parse_callback(line: &str, state: &str) -> Callback {
    let mut parts = line.split_ascii_whitespace();
    let (Some("GET"), Some(target), Some("HTTP/1.1" | "HTTP/1.0"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Callback::Invalid;
    };
    let Some((path, _)) = target.split_once('?') else {
        return Callback::Invalid;
    };
    if path != CALLBACK_PATH {
        return Callback::Invalid;
    }
    let Ok(url) = Url::parse(&format!("http://localhost{target}")) else {
        return Callback::Invalid;
    };
    let query: Vec<_> = url.query_pairs().collect();
    let read = |name: &str| {
        let mut values = query.iter().filter(|(key, _)| key == name);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value.as_ref())
    };
    if !read("state")
        .is_some_and(|value| crate::ingest::constant_time_eq(value.as_bytes(), state.as_bytes()))
    {
        return Callback::Invalid;
    }
    match (read("code"), read("error")) {
        (Some(code), None) if !code.is_empty() => Callback::Code(code.into()),
        (None, Some(_)) => Callback::Denied,
        _ => Callback::Invalid,
    }
}

async fn browser_callback(stream: &mut TcpStream, state: &str) -> std::io::Result<Callback> {
    let mut reader = BufReader::new(&mut *stream).take(4096);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let mut callback = if line.ends_with("\r\n") {
        parse_callback(&line, state)
    } else {
        Callback::Invalid
    };
    if callback != Callback::Invalid {
        loop {
            line.clear();
            reader.read_line(&mut line).await?;
            if line == "\r\n" {
                break;
            }
            if !line.ends_with("\r\n") {
                callback = Callback::Invalid;
                break;
            }
        }
    }
    let (status, body) = match &callback {
        Callback::Code(_) => (
            "200 OK",
            "Linear authorization received. Return to Cogmint to finish.",
        ),
        Callback::Denied => (
            "200 OK",
            "Linear authorization was declined. You can return to Cogmint.",
        ),
        Callback::Invalid => ("400 Bad Request", "Invalid Cogmint callback."),
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await?;
    Ok(callback)
}

async fn wait_for_code(listener: TcpListener, state: &str) -> AppResult<String> {
    tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            let (mut stream, _) = listener.accept().await?;
            match tokio::time::timeout(Duration::from_secs(2), browser_callback(&mut stream, state))
                .await
            {
                Ok(Ok(Callback::Code(code))) => return Ok(code),
                Ok(Ok(Callback::Denied)) => {
                    return Err(AppError::InvalidInput(
                        "Linear authorization was declined".into(),
                    ));
                }
                _ => {}
            }
        }
    })
    .await
    .map_err(|_| AppError::External("Timed out waiting for Linear authorization".into()))?
}

fn client() -> AppResult<Client> {
    Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::External("Could not initialize the Linear connection".into()))
}

pub(super) async fn authorize(app: &AppHandle, client_id: &str) -> AppResult<Identity> {
    #[derive(Deserialize)]
    struct Token {
        access_token: String,
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, CALLBACK_PORT))
        .await
        .map_err(|_| {
            AppError::External(format!(
                "Linear OAuth callback port {CALLBACK_PORT} is unavailable"
            ))
        })?;
    let state = random_value()?;
    let verifier = random_value()?;
    app.opener()
        .open_url(
            authorization_url(client_id, &state, &verifier).to_string(),
            None::<&str>,
        )
        .map_err(|_| AppError::External("Could not open Linear in the browser".into()))?;
    let code = wait_for_code(listener, &state).await?;
    let client = client()?;
    let token: Token = client
        .post(TOKEN)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("redirect_uri", &redirect_uri()),
            ("code", &code),
            ("code_verifier", &verifier),
        ])
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| AppError::External("Linear rejected the authorization code".into()))?
        .json()
        .await
        .map_err(|_| AppError::External("Linear did not return an access token".into()))?;
    lookup_identity(
        &client,
        &format!("Bearer {}", token.access_token),
        AuthMode::App,
    )
    .await
}

pub(super) async fn verify_api_key(key: &str) -> AppResult<Identity> {
    lookup_identity(&client()?, key, AuthMode::ApiKey).await
}

async fn lookup_identity(
    client: &Client,
    authorization: &str,
    mode: AuthMode,
) -> AppResult<Identity> {
    #[derive(Deserialize)]
    struct Entity {
        id: String,
    }
    #[derive(Deserialize)]
    struct Data {
        viewer: Entity,
        organization: Entity,
    }
    #[derive(Deserialize)]
    struct Response {
        data: Option<Data>,
    }

    let failed = || AppError::External("Linear could not verify the account and workspace".into());
    let mut header = reqwest::header::HeaderValue::from_str(authorization).map_err(|_| failed())?;
    header.set_sensitive(true);
    let response: Response = client.post(GRAPHQL)
        .header(reqwest::header::AUTHORIZATION, header)
        .json(&serde_json::json!({ "query": "query CogmintIdentity { viewer { id } organization { id } }" }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| failed())?
        .json()
        .await
        .map_err(|_| failed())?;
    let data = response.data.ok_or_else(failed)?;
    Ok(Identity {
        mode,
        user_id: data.viewer.id,
        organization_id: data.organization.id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_requests_an_assignable_app_with_s256_pkce() {
        let url = authorization_url(
            "app test",
            "test-state",
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        );
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["client_id"], "app test");
        assert_eq!(
            query["redirect_uri"],
            "http://localhost:7810/linear/oauth/callback"
        );
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["actor"], "app");
        assert_eq!(query["scope"], "read,app:assignable");
        assert_eq!(query["state"], "test-state");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(
            query["code_challenge"],
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(!query.contains_key("client_secret"));
    }

    #[test]
    fn loopback_callback_accepts_only_matching_state_once_per_request() {
        let callback =
            |query| parse_callback(&format!("GET {CALLBACK_PATH}?{query} HTTP/1.1"), "state");
        assert_eq!(
            callback("state=state&code=abc%2B123"),
            Callback::Code("abc+123".into())
        );
        assert_eq!(callback("state=wrong&code=abc"), Callback::Invalid);
        assert_eq!(
            callback("state=state&state=wrong&code=abc"),
            Callback::Invalid
        );
        assert_eq!(callback("code=abc"), Callback::Invalid);
        assert_eq!(
            callback("state=state&error=access_denied"),
            Callback::Denied
        );
        assert_eq!(
            parse_callback("GET /?state=state&code=abc HTTP/1.1", "state"),
            Callback::Invalid
        );
    }
}
