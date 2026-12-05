use std::future::Future;

use crate::adapters::reply::{
    load_connector_tokens, post_result, render_reply, target_for_verified_delivery,
    ConnectorTokens, ReplyError, ReplyTarget,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::JobStatus;

/// Mark the job integrated and send its result to its exact verified delivery, if any.
/// The return value distinguishes a posted reply from a local-only completion.
pub async fn complete_job(db: &Database, id: &str, summary: Option<&str>) -> AppResult<bool> {
    complete_job_with(db, id, summary, |tokens, target, summary| async move {
        post_result(&tokens, &target, &summary).await
    })
    .await
}

async fn complete_job_with<F>(
    db: &Database,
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
    if let Some(source) = job.intent.source.strip_prefix("webhook:") {
        let delivery = db.find_webhook_delivery(source, &job.intent.delivery_id)?;
        if let Some(delivery) = delivery.filter(|delivery| delivery.connector) {
            let summary = summary
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidInput("Enter a job result to reply to the connector".into())
                })?;
            let target = target_for_verified_delivery(db, &delivery, now.timestamp().max(0) as u64)
                .map_err(|err| AppError::External(err.to_string()))?;
            let tokens = load_connector_tokens(db)?;
            render_reply(&target, summary, tokens.token_for(&target))
                .map_err(|err| AppError::External(err.to_string()))?;
            reply = Some((tokens, target, summary.to_owned()));
        }
    }
    // Only the caller that wins the status transition may send. A timeout is
    // ambiguous, so never automatically resend a potentially accepted reply.
    db.transition_job(id, JobStatus::Integrated, now.timestamp_millis())?;
    if let Some((tokens, target, summary)) = reply {
        send(tokens, target, summary).await.map_err(|err| {
            AppError::External(format!(
                "Job marked integrated, but delivery of its reply could not be confirmed: {err}"
            ))
        })?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::slack_store::SlackSettings;
    use crate::jobs::{build_plan, Capability, Intent, JobRecord};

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
            created_at: 0,
            updated_at: 0,
            panes: vec![],
        })
        .unwrap();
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

        assert!(complete_job(&db, "job", Some(" ")).await.is_err());
        assert_eq!(
            db.find_job("job").unwrap().unwrap().status,
            JobStatus::Review
        );
        let sent = complete_job_with(
            &db,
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
            complete_job_with(&db, "job", Some("done"), |_, _, _| async {
                panic!("duplicate completion must not send")
            })
            .await
            .is_err()
        );
        assert!(!complete_job_with(&db, "local", None, |_, _, _| async {
            panic!("a generic source named slack must not send")
        })
        .await
        .unwrap());
    }
}
