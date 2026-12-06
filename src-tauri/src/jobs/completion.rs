use std::future::Future;

use crate::adapters::github_app::GitHubApp;
use crate::adapters::reply::{
    credentials_for_reply, post_result, render_reply, target_for_verified_delivery,
    ConnectorTokens, ReplyError, ReplyTarget,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::ingest::store::WebhookDelivery;
use crate::jobs::{JobRecord, JobReplyStatus, JobStatus};

/// Mark the job integrated and send its result to its exact verified delivery, if any.
/// The return value distinguishes a posted reply from a local-only completion.
pub async fn complete_job(
    db: &Database,
    app: &GitHubApp,
    id: &str,
    summary: Option<&str>,
) -> AppResult<bool> {
    complete_job_with(db, app, id, summary, |tokens, target, summary| async move {
        post_result(&tokens, &target, &summary).await
    })
    .await
}

async fn complete_job_with<F>(
    db: &Database,
    app: &GitHubApp,
    id: &str,
    summary: Option<&str>,
    send: impl FnOnce(ConnectorTokens, ReplyTarget, String) -> F,
) -> AppResult<bool>
where
    F: Future<Output = Result<(), ReplyError>>,
{
    let job = db
        .find_job(id)?
        .ok_or_else(|| AppError::InvalidInput("Job not found".into()))?;
    let mut reply = None;
    let now = chrono::Utc::now();
    let summary = summary.map(str::trim).filter(|text| !text.is_empty());
    if let Some(delivery) = connector_delivery(db, &job)? {
        let summary = summary.ok_or_else(|| {
            AppError::InvalidInput("Enter a job result to reply to the connector".into())
        })?;
        let target =
            match target_for_verified_delivery(db, &delivery, now.timestamp().max(0) as u64) {
                Ok(target) => target,
                Err(err) => {
                    let (status, outcome) = match err {
                        ReplyError::Expired(_) => (JobReplyStatus::Expired, Ok(false)),
                        ReplyError::NoTarget("discord") => (
                            JobReplyStatus::Rejected,
                            Err(AppError::External(format!("Job integrated locally: {err}"))),
                        ),
                        _ => return Err(AppError::External(err.to_string())),
                    };
                    db.transition_job_with_reply(
                        id,
                        JobStatus::Integrated,
                        now.timestamp_millis(),
                        Some(status),
                        Some(summary),
                    )?;
                    return outcome;
                }
            };
        let tokens = reply_credentials(db, app, &delivery, &target, summary).await?;
        reply = Some((tokens, target, summary.to_owned()));
    }
    // Persist uncertainty before sending so a crash or timeout does not make
    // a possibly delivered reply eligible to resend.
    db.transition_job_with_reply(
        id,
        JobStatus::Integrated,
        now.timestamp_millis(),
        reply.as_ref().map(|_| JobReplyStatus::Unconfirmed),
        summary,
    )?;
    if let Some((tokens, target, summary)) = reply {
        return deliver_reply(db, id, tokens, target, &summary, send).await;
    }
    Ok(false)
}

pub async fn resend_job_reply(db: &Database, app: &GitHubApp, id: &str) -> AppResult<bool> {
    resend_job_reply_with(db, app, id, |tokens, target, summary| async move {
        post_result(&tokens, &target, &summary).await
    })
    .await
}

async fn resend_job_reply_with<F>(
    db: &Database,
    app: &GitHubApp,
    id: &str,
    send: impl FnOnce(ConnectorTokens, ReplyTarget, String) -> F,
) -> AppResult<bool>
where
    F: Future<Output = Result<(), ReplyError>>,
{
    let job = db
        .find_job(id)?
        .ok_or_else(|| AppError::InvalidInput("Job not found".into()))?;
    let summary = job
        .reply_summary
        .as_deref()
        .filter(|_| {
            job.status == JobStatus::Integrated
                && job.reply_status == Some(JobReplyStatus::Rejected)
        })
        .ok_or_else(|| AppError::InvalidInput("Only a rejected job reply can be resent".into()))?;
    let delivery = connector_delivery(db, &job)?
        .ok_or_else(|| AppError::InvalidInput("Verified connector delivery not found".into()))?;
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let target = match target_for_verified_delivery(db, &delivery, now) {
        Ok(target) => target,
        Err(ReplyError::Expired(_)) => {
            db.update_job_reply(id, JobReplyStatus::Rejected, JobReplyStatus::Expired)?;
            return Ok(false);
        }
        Err(err) => return Err(AppError::External(err.to_string())),
    };
    let tokens = reply_credentials(db, app, &delivery, &target, summary).await?;
    db.update_job_reply(id, JobReplyStatus::Rejected, JobReplyStatus::Unconfirmed)?;
    deliver_reply(db, id, tokens, target, summary, send).await
}

pub(crate) fn connector_delivery(
    db: &Database,
    job: &JobRecord,
) -> AppResult<Option<WebhookDelivery>> {
    let Some(source @ ("slack" | "telegram" | "github" | "discord")) =
        job.intent.source.strip_prefix("webhook:")
    else {
        return Ok(None);
    };
    Ok(db
        .find_webhook_delivery(source, &job.intent.delivery_id)?
        .filter(|delivery| delivery.connector))
}

async fn reply_credentials(
    db: &Database,
    app: &GitHubApp,
    delivery: &WebhookDelivery,
    target: &ReplyTarget,
    summary: &str,
) -> AppResult<ConnectorTokens> {
    let tokens = credentials_for_reply(db, app, delivery, target).await?;
    render_reply(target, summary, tokens.token_for(target))
        .map_err(|err| AppError::External(err.to_string()))?;
    Ok(tokens)
}

async fn deliver_reply<F>(
    db: &Database,
    id: &str,
    tokens: ConnectorTokens,
    target: ReplyTarget,
    summary: &str,
    send: impl FnOnce(ConnectorTokens, ReplyTarget, String) -> F,
) -> AppResult<bool>
where
    F: Future<Output = Result<(), ReplyError>>,
{
    let result = send(tokens, target, summary.to_owned()).await;
    match result {
        Ok(()) => {
            db.update_job_reply(id, JobReplyStatus::Unconfirmed, JobReplyStatus::Sent)?;
            Ok(true)
        }
        Err(err @ ReplyError::Refused(..)) => {
            db.update_job_reply(id, JobReplyStatus::Unconfirmed, JobReplyStatus::Rejected)?;
            Err(AppError::External(err.to_string()))
        }
        Err(err) => Err(AppError::External(format!(
            "Delivery of the job reply could not be confirmed: {err}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::slack_store::SlackSettings;
    use crate::jobs::{build_plan, Capability, Intent};

    fn job(db: &Database, id: &str, delivery_id: &str) {
        let intent = Intent {
            source: "webhook:slack".into(),
            delivery_id: delivery_id.into(),
            actor: "slack".into(),
            reply_to: None,
            text: "review this".into(),
            repo_path: "/repo".into(),
            capability: Capability::Read,
        };
        db.upsert_job(&JobRecord {
            id: id.into(),
            plan: build_plan(&intent, 1, id),
            intent,
            status: JobStatus::Review,
            reply_status: None,
            reply_summary: None,
            created_at: 0,
            updated_at: 0,
            panes: vec![],
            headless: None,
        })
        .unwrap();
    }

    #[tokio::test]
    async fn legacy_verified_github_jobs_can_collect_and_send_a_result_after_upgrade() {
        use crate::adapters::github_store::GitHubSettings;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let db = Database::open(&path).unwrap();
        db.save_github_settings(&GitHubSettings {
            token: "test-pat".into(),
            allowed_repos: vec!["octocat/hello-world".into()],
            ..Default::default()
        })
        .unwrap();
        let body = r#"{"repository":{"full_name":"octocat/hello-world"},"issue":{"number":42}}"#;
        db.lock_conn().unwrap().execute(
            "INSERT INTO webhook_deliveries (id, source, timestamp, body, received_at, body_digest)
             VALUES ('legacy', 'github', 1, ?1, 1, X'01')",
            [body],
        ).unwrap();
        db.record_webhook_delivery("generic", "github", 2, body)
            .unwrap();
        for id in ["legacy", "generic"] {
            job(&db, id, id);
            let mut record = db.find_job(id).unwrap().unwrap();
            record.intent.source = "webhook:github".into();
            db.upsert_job(&record).unwrap();
        }
        assert!(db.latest_connector_delivery("github").unwrap().is_none());
        assert!(db
            .find_job("legacy")
            .unwrap()
            .unwrap()
            .intent
            .reply_to
            .is_none());
        drop(db);

        let db = Database::open(&path).unwrap();
        let app = GitHubApp::default();
        assert_eq!(
            db.latest_connector_delivery("github").unwrap().unwrap().id,
            "legacy"
        );
        assert_eq!(
            db.find_job("legacy")
                .unwrap()
                .unwrap()
                .intent
                .reply_to
                .as_deref(),
            Some("github")
        );
        assert!(complete_job(&db, &app, "legacy", None).await.is_err());
        assert!(complete_job_with(
            &db,
            &app,
            "legacy",
            Some("result"),
            |tokens, target, result| async move {
                assert_eq!(tokens.token_for(&target), "test-pat");
                assert_eq!(
                    target,
                    ReplyTarget::GitHub {
                        repo: "octocat/hello-world".into(),
                        issue_number: 42
                    }
                );
                assert_eq!(result, "result");
                Ok(())
            }
        )
        .await
        .unwrap());
        assert!(db
            .find_job("generic")
            .unwrap()
            .unwrap()
            .intent
            .reply_to
            .is_none());
        assert!(
            !complete_job_with(&db, &app, "generic", None, |_, _, _| async {
                panic!("generic GitHub-named deliveries must not send replies")
            })
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    async fn an_expired_slack_reply_still_integrates_the_job() {
        let db = Database::open_in_memory().unwrap();
        db.save_slack_settings(&SlackSettings {
            allowed_channels: vec!["C123".into()],
            ..Default::default()
        })
        .unwrap();
        let body = "command=%2Fcogmint&text=review&channel_id=C123&trigger_id=123&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2Ffake";
        db.record_connector_delivery("expired", "slack", 1, body)
            .unwrap();
        job(&db, "job", "expired");

        let sent = complete_job_with(
            &db,
            &GitHubApp::default(),
            "job",
            Some("done"),
            |_, _, _| async { panic!("expired reply must not send") },
        )
        .await
        .unwrap();
        assert!(!sent);
        let saved = db.find_job("job").unwrap().unwrap();
        assert_eq!(saved.status, JobStatus::Integrated);
        assert_eq!(saved.reply_status, Some(JobReplyStatus::Expired));
        assert_eq!(saved.reply_summary.as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn a_discord_job_integrates_locally_when_its_channel_is_removed() {
        use crate::adapters::discord_store::DiscordSettings;

        let db = Database::open_in_memory().unwrap();
        let mut settings = DiscordSettings {
            allowed_channels: vec!["1234".into(), "5678".into()],
            ..Default::default()
        };
        db.save_discord_settings(&settings).unwrap();
        let body = r#"{"id":"111","application_id":"222","type":2,"channel_id":"1234","token":"fake-token","member":{"user":{"id":"44"}},"data":{"name":"cogmint","options":[{"name":"instruction","type":3,"value":"review this"}]}}"#;
        let now = chrono::Utc::now().timestamp() as u64;
        db.record_connector_delivery("111", "discord", now, body)
            .unwrap();
        job(&db, "job", "111");
        let mut record = db.find_job("job").unwrap().unwrap();
        record.intent.source = "webhook:discord".into();
        db.upsert_job(&record).unwrap();
        let delivery = connector_delivery(&db, &record).unwrap().unwrap();
        assert!(matches!(
            target_for_verified_delivery(&db, &delivery, now),
            Ok(ReplyTarget::Discord { .. })
        ));

        settings.allowed_channels.remove(0);
        db.save_discord_settings(&settings).unwrap();
        let err = complete_job_with(
            &db,
            &GitHubApp::default(),
            "job",
            Some("done"),
            |_, _, _| async { panic!("reply must not send to a removed channel") },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Job integrated locally"));
        let saved = db.find_job("job").unwrap().unwrap();
        assert_eq!(saved.status, JobStatus::Integrated);
        assert_eq!(saved.reply_status, Some(JobReplyStatus::Rejected));
        assert_eq!(saved.reply_summary.as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn posts_to_the_jobs_verified_thread_once_not_the_latest_delivery() {
        let db = Database::open_in_memory().unwrap();
        db.save_slack_settings(&SlackSettings {
            bot_user_id: "U_BOT".into(),
            bot_token: "fake-bot-token".into(),
            allowed_channels: vec!["C123".into()],
            ..Default::default()
        })
        .unwrap();
        let original = r#"{"event_id":"original","event":{"type":"app_mention","channel":"C123","user":"U9","text":"<@U_BOT> review this","thread_ts":"1234.0001","ts":"1234.0002"}}"#;
        db.record_connector_delivery("original", "slack", 1, original)
            .unwrap();
        db.record_connector_delivery(
            "later",
            "slack",
            2,
            &original.replace("1234.0001", "9999.0001"),
        )
        .unwrap();
        db.record_webhook_delivery("generic", "slack", 3, original)
            .unwrap();
        job(&db, "job", "original");
        job(&db, "local", "generic");

        let app = GitHubApp::default();
        assert!(complete_job(&db, &app, "job", Some(" ")).await.is_err());
        assert_eq!(
            db.find_job("job").unwrap().unwrap().status,
            JobStatus::Review
        );
        let sent = complete_job_with(
            &db,
            &app,
            "job",
            Some(" done "),
            |tokens, target, text| async move {
                assert_eq!(
                    target,
                    ReplyTarget::Slack {
                        channel: "C123".into(),
                        thread_ts: Some("1234.0001".into())
                    }
                );
                assert_eq!(tokens.token_for(&target), "fake-bot-token");
                assert_eq!(text, "done");
                Ok(())
            },
        )
        .await
        .unwrap();
        assert!(sent);
        assert!(
            complete_job_with(&db, &app, "job", Some("done"), |_, _, _| async {
                panic!("duplicate completion must not send")
            })
            .await
            .is_err()
        );
        assert!(
            !complete_job_with(&db, &app, "local", None, |_, _, _| async {
                panic!("a generic source named slack must not send")
            })
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    async fn a_rejected_reply_can_be_resent_with_new_credentials_but_a_timeout_cannot() {
        let app = GitHubApp::default();
        let db = Database::open_in_memory().unwrap();
        let mut settings = SlackSettings {
            bot_user_id: "U_BOT".into(),
            bot_token: "old-fake-token".into(),
            allowed_channels: vec!["C123".into()],
            ..Default::default()
        };
        db.save_slack_settings(&settings).unwrap();
        let body = r#"{"event_id":"original","event":{"type":"app_mention","channel":"C123","user":"U9","text":"<@U_BOT> review this","thread_ts":"1234.0001","ts":"1234.0002"}}"#;
        db.record_connector_delivery("original", "slack", 1, body)
            .unwrap();
        job(&db, "rejected", "original");
        job(&db, "uncertain", "original");

        assert!(
            complete_job_with(&db, &app, "rejected", Some("result"), |_, _, _| async {
                Err(ReplyError::Refused("slack", 200, "invalid_auth".into()))
            })
            .await
            .is_err()
        );
        let rejected = db.find_job("rejected").unwrap().unwrap();
        assert_eq!(rejected.status, JobStatus::Integrated);
        assert_eq!(rejected.reply_status, Some(JobReplyStatus::Rejected));
        assert_eq!(rejected.reply_summary.as_deref(), Some("result"));

        settings.bot_token = "new-fake-token".into();
        db.save_slack_settings(&settings).unwrap();
        assert!(resend_job_reply_with(&db, &app, "rejected", |tokens, target, summary| async move {
            assert_eq!(tokens.token_for(&target), "new-fake-token");
            assert!(matches!(target, ReplyTarget::Slack { thread_ts: Some(ts), .. } if ts == "1234.0001"));
            assert_eq!(summary, "result");
            Ok(())
        }).await.unwrap());
        assert_eq!(
            db.find_job("rejected").unwrap().unwrap().reply_status,
            Some(JobReplyStatus::Sent)
        );
        assert_eq!(
            db.find_job("rejected")
                .unwrap()
                .unwrap()
                .reply_summary
                .as_deref(),
            Some("result")
        );
        assert!(
            resend_job_reply_with(&db, &app, "rejected", |_, _, _| async {
                panic!("a sent reply must not be resent")
            })
            .await
            .is_err()
        );

        assert!(
            complete_job_with(&db, &app, "uncertain", Some("result"), |_, _, _| async {
                Err(ReplyError::Transport("slack", "timed out".into()))
            })
            .await
            .is_err()
        );
        assert_eq!(
            db.find_job("uncertain").unwrap().unwrap().reply_status,
            Some(JobReplyStatus::Unconfirmed)
        );
        assert_eq!(
            db.find_job("uncertain")
                .unwrap()
                .unwrap()
                .reply_summary
                .as_deref(),
            Some("result")
        );
        assert!(
            resend_job_reply_with(&db, &app, "uncertain", |_, _, _| async {
                panic!("an unconfirmed reply must not be resent")
            })
            .await
            .is_err()
        );
    }
}
