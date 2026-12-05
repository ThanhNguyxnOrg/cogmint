use super::Provider;
use crate::error::{AppError, AppResult};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use ring::{digest, rand};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{timeout, Duration};

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";

#[derive(Deserialize)]
pub struct Token {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
}

pub async fn authorize(
    http: &Client,
    provider: Provider,
    client_id: &str,
    client_secret: &str,
) -> AppResult<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let redirect = format!(
        "http://127.0.0.1:{}/oauth/callback",
        listener.local_addr()?.port()
    );
    let verifier = random_token()?;
    let state = random_token()?;
    let challenge = URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
    let url = Url::parse_with_params(
        AUTH_URL,
        [
            ("client_id", client_id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", provider.scope()),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )
    .map_err(|_| AppError::External("Could not construct Google authorization URL".into()))?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(|_| {
        AppError::External("Could not open Google authorization in your browser".into())
    })?;
    let code = timeout(Duration::from_secs(180), accept_callback(&listener, &state))
        .await
        .map_err(|_| AppError::External("Google authorization timed out".into()))??;
    let token = exchange(
        http,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )
    .await
    .map_err(|error| AppError::External(error.message))?;
    token.refresh_token.filter(|s| !s.is_empty()).ok_or_else(|| {
        AppError::External("Google did not return an offline refresh token; remove cogmint from your Google account and retry".into())
    })
}

fn random_token() -> AppResult<String> {
    use rand::SecureRandom;
    let mut bytes = [0; 32];
    rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::External("Could not generate OAuth randomness".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

async fn accept_callback(listener: &TcpListener, state: &str) -> AppResult<String> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        match timeout(Duration::from_secs(2), callback_request(&mut stream, state)).await {
            Ok(Ok(Some(Ok(code)))) => return Ok(code),
            Ok(Ok(Some(Err(())))) => {
                return Err(AppError::External(
                    "Google authorization was declined".into(),
                ));
            }
            _ => {}
        }
    }
}

async fn callback_request(
    stream: &mut TcpStream,
    state: &str,
) -> std::io::Result<Option<Result<String, ()>>> {
    let mut request = String::new();
    tokio::io::BufReader::new(&mut *stream)
        .take(8192)
        .read_line(&mut request)
        .await?;
    let result = callback_code(&request, state);
    let (status, body) = match result {
        Some(Ok(_)) => (
            "200 OK",
            "Authorization received. Return to cogmint to finish connecting.",
        ),
        Some(Err(())) => ("200 OK", "Authorization was declined. Return to cogmint."),
        None => ("400 Bad Request", "Invalid OAuth callback."),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\n\r\n{body}",
        body.len(),
    );
    let _ = stream.write_all(response.as_bytes()).await;
    Ok(result)
}

fn callback_code(request: &str, state: &str) -> Option<Result<String, ()>> {
    let mut parts = request.strip_suffix("\r\n")?.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    if !matches!(parts.next()?, "HTTP/1.0" | "HTTP/1.1") || parts.next().is_some() {
        return None;
    }
    let query = target.strip_prefix("/oauth/callback?")?;
    let parsed = Url::parse(&format!("http://127.0.0.1/oauth/callback?{query}")).ok()?;
    let mut returned_state = None;
    let mut code = None;
    let mut denied = false;
    for (key, value) in parsed.query_pairs() {
        match key.as_ref() {
            "state" if returned_state.is_none() => returned_state = Some(value),
            "code" if code.is_none() && !value.is_empty() => code = Some(value),
            "error" if !denied => denied = true,
            "state" | "code" | "error" => return None,
            _ => {}
        }
    }
    if !bool::from(returned_state?.as_bytes().ct_eq(state.as_bytes())) {
        return None;
    }
    match (denied, code) {
        (true, None) => Some(Err(())),
        (false, Some(code)) => Some(Ok(code.into_owned())),
        _ => None,
    }
}

pub async fn refresh(
    http: &Client,
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
) -> Result<Token, super::poll::Error> {
    exchange(
        http,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("refresh_token", refresh_token),
        ],
    )
    .await
}

async fn exchange(http: &Client, params: &[(&str, &str)]) -> Result<Token, super::poll::Error> {
    super::poll::read_json(http.post(TOKEN_URL).form(params), "Google token endpoint").await
}

#[cfg(test)]
mod tests {
    use super::callback_code;

    #[test]
    fn accepts_only_the_matching_callback_and_decodes_the_code() {
        let request = |query| format!("GET /oauth/callback?{query} HTTP/1.1\r\n");
        assert_eq!(
            callback_code(&request("code=a%2Bb&state=local"), "local"),
            Some(Ok("a+b".into()))
        );
        assert_eq!(callback_code(&request("code=x&state=other"), "local"), None);
        assert_eq!(
            callback_code(&request("code=x&state=local&state=other"), "local"),
            None
        );
        assert_eq!(
            callback_code(&request("error=access_denied&state=local"), "local"),
            Some(Err(()))
        );
    }
}
