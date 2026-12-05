use std::collections::HashMap;
use std::time::Duration;

use base64::{engine::general_purpose, Engine};
use chrono::{DateTime, Utc};
use ring::{digest, rand, signature};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::github_store::GitHubSettings;
use super::reply::{repo_parts, GITHUB_API_ROOT};
use crate::error::{AppError, AppResult};
use crate::jobs::JobStatus;

pub fn signing_key(pem: &str) -> AppResult<signature::RsaKeyPair> {
    let invalid = || AppError::InvalidInput("Enter a valid GitHub App RSA private key PEM".into());
    if pem.len() > 16 * 1024 {
        return Err(invalid());
    }
    let mut lines = pem.trim().lines();
    let (footer, pkcs8) = match lines.next().map(str::trim) {
        Some("-----BEGIN RSA PRIVATE KEY-----") => ("-----END RSA PRIVATE KEY-----", false),
        Some("-----BEGIN PRIVATE KEY-----") => ("-----END PRIVATE KEY-----", true),
        _ => return Err(invalid()),
    };
    let body = lines.collect::<Vec<_>>();
    let (end, encoded) = body.split_last().ok_or_else(invalid)?;
    if end.trim() != footer {
        return Err(invalid());
    }
    let der = general_purpose::STANDARD
        .decode(encoded.iter().map(|line| line.trim()).collect::<String>())
        .map_err(|_| invalid())?;
    if pkcs8 {
        signature::RsaKeyPair::from_pkcs8(&der)
    } else {
        signature::RsaKeyPair::from_der(&der)
    }
    .map_err(|_| invalid())
}

fn jwt_input(app_id: &str, now: i64) -> String {
    let base64 = general_purpose::URL_SAFE_NO_PAD;
    let header = base64.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = json!({ "iss": app_id, "iat": now - 60, "exp": now + 540 });
    format!("{header}.{}", base64.encode(claims.to_string()))
}

fn app_jwt(settings: &GitHubSettings, now: i64) -> AppResult<String> {
    let input = jwt_input(&settings.app_id, now);
    let key = signing_key(&settings.app_private_key)?;
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &signature::RSA_PKCS1_SHA256,
        &rand::SystemRandom::new(),
        input.as_bytes(),
        &mut signature,
    )
    .map_err(|_| AppError::External("Could not sign a GitHub App JWT".into()))?;
    Ok(format!(
        "{input}.{}",
        general_purpose::URL_SAFE_NO_PAD.encode(signature)
    ))
}

#[derive(Deserialize)]
struct InstallationToken {
    token: String,
    expires_at: DateTime<Utc>,
}

impl InstallationToken {
    fn reusable(&self, now: DateTime<Utc>) -> bool {
        !self.token.is_empty() && self.expires_at - now > chrono::TimeDelta::minutes(1)
    }
}

#[derive(Default)]
struct TokenCache {
    app_id: String,
    key_digest: Vec<u8>,
    tokens: HashMap<u64, InstallationToken>,
}

#[derive(Default)]
pub struct GitHubApp {
    cache: Mutex<TokenCache>,
    pub(crate) checks: Mutex<()>,
}

impl GitHubApp {
    pub async fn installation_token(
        &self,
        settings: &GitHubSettings,
        installation_id: u64,
    ) -> AppResult<String> {
        let key_digest = digest::digest(&digest::SHA256, settings.app_private_key.as_bytes());
        let mut cache = self.cache.lock().await;
        if cache.app_id != settings.app_id || cache.key_digest != key_digest.as_ref() {
            cache.app_id.clone_from(&settings.app_id);
            cache.key_digest = key_digest.as_ref().to_vec();
            cache.tokens.clear();
        }
        let now = Utc::now();
        cache.tokens.retain(|_, token| token.reusable(now));
        if let Some(token) = cache.tokens.get(&installation_id) {
            return Ok(token.token.clone());
        }
        let jwt = app_jwt(settings, now.timestamp())?;
        let response = api_request(
            reqwest::Method::POST,
            &format!("/app/installations/{installation_id}/access_tokens"),
            &jwt,
        )?
        .send()
        .await;
        let token = api_response(response, "create an installation token")
            .await?
            .json::<InstallationToken>()
            .await
            .map_err(|_| {
                AppError::External("GitHub returned an invalid installation token".into())
            })?;
        if !token.reusable(Utc::now()) {
            return Err(AppError::External(
                "GitHub returned an empty or expiring installation token".into(),
            ));
        }
        let value = token.token.clone();
        cache.tokens.insert(installation_id, token);
        Ok(value)
    }
}

pub fn installation_id(body: &str) -> Option<u64> {
    installation(&serde_json::from_str(body).ok()?)
}

fn installation(payload: &Value) -> Option<u64> {
    payload
        .pointer("/installation/id")?
        .as_u64()
        .filter(|id| *id > 0)
}

pub struct CheckTarget {
    installation_id: u64,
    repo: String,
    head_sha: String,
}

impl CheckTarget {
    pub fn from_delivery(body: &str, settings: &GitHubSettings) -> Option<Self> {
        let payload: Value = serde_json::from_str(body).ok()?;
        let repo = repo_parts(
            payload
                .pointer("/repository/full_name")
                .and_then(Value::as_str),
        )?;
        if !settings.triggers().allows_repo(&repo) {
            return None;
        }
        let head_sha = payload
            .pointer("/pull_request/head/sha")
            .or_else(|| payload.get("after"))?
            .as_str()?;
        if head_sha.len() != 40
            || !head_sha.bytes().all(|b| b.is_ascii_hexdigit())
            || head_sha.bytes().all(|b| b == b'0')
        {
            return None;
        }
        Some(Self {
            installation_id: installation(&payload)?,
            repo,
            head_sha: head_sha.into(),
        })
    }

    pub async fn start(
        &self,
        app: &GitHubApp,
        settings: &GitHubSettings,
        job_id: &str,
    ) -> AppResult<u64> {
        let token = app
            .installation_token(settings, self.installation_id)
            .await?;
        let response = api_request(
            reqwest::Method::POST,
            &format!("/repos/{}/check-runs", self.repo),
            &token,
        )?
        .json(&self.start_payload(job_id))
        .send()
        .await;
        #[derive(Deserialize)]
        struct CreatedRun {
            id: u64,
        }
        Ok(api_response(response, "create a check run")
            .await?
            .json::<CreatedRun>()
            .await
            .map_err(|_| AppError::External("GitHub returned an invalid check run".into()))?
            .id)
    }

    pub async fn complete(
        &self,
        app: &GitHubApp,
        settings: &GitHubSettings,
        check_id: u64,
        status: JobStatus,
    ) -> AppResult<()> {
        let Some(payload) = completion_payload(status) else {
            return Ok(());
        };
        let token = app
            .installation_token(settings, self.installation_id)
            .await?;
        let response = api_request(
            reqwest::Method::PATCH,
            &format!("/repos/{}/check-runs/{check_id}", self.repo),
            &token,
        )?
        .json(&payload)
        .send()
        .await;
        api_response(response, "complete a check run").await?;
        Ok(())
    }

    fn start_payload(&self, job_id: &str) -> Value {
        json!({
            "name": "Cogmint job",
            "head_sha": self.head_sha,
            "external_id": job_id,
            "status": "in_progress",
        })
    }
}

fn completion_payload(status: JobStatus) -> Option<Value> {
    let (conclusion, summary) = match status {
        JobStatus::Integrated => ("success", "The job was marked integrated in Cogmint."),
        JobStatus::Failed => ("failure", "The job was marked failed in Cogmint."),
        JobStatus::Cancelled => ("cancelled", "The job was cancelled in Cogmint."),
        _ => return None,
    };
    Some(json!({
        "status": "completed",
        "conclusion": conclusion,
        "output": { "title": "Cogmint job", "summary": summary },
    }))
}

fn api_request(
    method: reqwest::Method,
    path: &str,
    bearer: &str,
) -> AppResult<reqwest::RequestBuilder> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Cogmint/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::External("Could not build a GitHub API client".into()))?;
    Ok(client
        .request(method, format!("{GITHUB_API_ROOT}{path}"))
        .bearer_auth(bearer)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28"))
}

async fn api_response(
    response: Result<reqwest::Response, reqwest::Error>,
    action: &str,
) -> AppResult<reqwest::Response> {
    let response = response
        .map_err(|_| AppError::External(format!("Could not connect to GitHub to {action}")))?;
    if !response.status().is_success() {
        return Err(AppError::External(format!(
            "GitHub could not {action} (HTTP {})",
            response.status().as_u16()
        )));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwt_uses_rs256_and_bounded_claims() {
        let input = jwt_input("123", 1_000);
        let (header, claims) = input.split_once('.').unwrap();
        let decode = |part: &str| {
            serde_json::from_slice::<Value>(&general_purpose::URL_SAFE_NO_PAD.decode(part).unwrap())
                .unwrap()
        };
        assert_eq!(decode(header), json!({"alg": "RS256", "typ": "JWT"}));
        assert_eq!(
            decode(claims),
            json!({"iss": "123", "iat": 940, "exp": 1540})
        );
    }

    #[test]
    fn cached_token_stops_being_reusable_one_minute_before_expiry() {
        let expiry = DateTime::from_timestamp(1_000, 0).unwrap();
        let token = InstallationToken {
            token: "test".into(),
            expires_at: expiry,
        };
        assert!(token.reusable(DateTime::from_timestamp(939, 0).unwrap()));
        assert!(!token.reusable(DateTime::from_timestamp(940, 0).unwrap()));
        assert!(!token.reusable(expiry));
    }

    #[test]
    fn check_payloads_use_only_the_verified_installations_allowed_repo_and_head() {
        let sha = "a".repeat(40);
        let body = json!({
            "installation": { "id": 49 },
            "repository": { "full_name": "octocat/hello-world" },
            "pull_request": { "head": { "sha": sha } },
        })
        .to_string();
        let mut settings = GitHubSettings::default();
        assert!(CheckTarget::from_delivery(&body, &settings).is_none());
        settings.allowed_repos.push("octocat/hello-world".into());
        let target = CheckTarget::from_delivery(&body, &settings).unwrap();
        assert_eq!(target.installation_id, 49);
        assert_eq!(
            target.start_payload("job-1"),
            json!({
                "name": "Cogmint job", "head_sha": sha, "status": "in_progress", "external_id": "job-1",
            })
        );
        assert!(CheckTarget::from_delivery(&body.replace(&sha, "invalid"), &settings).is_none());
        assert!(completion_payload(JobStatus::Review).is_none());
        for (status, expected) in [
            (JobStatus::Integrated, "success"),
            (JobStatus::Failed, "failure"),
            (JobStatus::Cancelled, "cancelled"),
        ] {
            let payload = completion_payload(status).unwrap();
            assert_eq!(payload["status"], "completed");
            assert_eq!(payload["conclusion"], expected);
            assert!(!payload["output"]["summary"].as_str().unwrap().is_empty());
        }
    }
}
