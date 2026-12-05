use super::*;
use crate::db::{ProjectRecord, WorkspaceRecord};
use crate::jobs::JobStatus;
use serde_json::json;

const NOW: u64 = 1_676_056_940_508;
const SECRET: &str = "linear-example-signing-secret";
const DELIVERY_ID: &str = "234d1a4e-b617-4388-90fe-adc3633d6b72";

fn identity(mode: AuthMode) -> Identity {
    Identity {
        mode,
        user_id: "target".into(),
        organization_id: "organization".into(),
    }
}

fn assignment(field: &str, timestamp: u64) -> Value {
    json!({
        "type": "Issue",
        "action": "update",
        "organizationId": "organization",
        "webhookTimestamp": timestamp,
        "actor": {"id": "requester"},
        "data": {
            "id": "issue-id",
            "updatedAt": "2023-02-10T18:02:20.000Z",
            "identifier": "ENG-42",
            "title": "Fix the build",
            "description": "Check the regression.",
            (field): "target"
        },
        "updatedFrom": {(field): null},
        "url": "https://linear.app/example/issue/ENG-42/fix-the-build"
    })
}

fn assigned_at_creation(field: &str, timestamp: u64) -> Value {
    let mut payload = assignment(field, timestamp);
    payload["action"] = json!("create");
    payload.as_object_mut().unwrap().remove("updatedFrom");
    payload
}

fn signed(body: &[u8], delivery_id: &str) -> Vec<(String, String)> {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, SECRET.as_bytes());
    vec![
        (
            "linear-signature".into(),
            hex::encode(ring::hmac::sign(&key, body)),
        ),
        ("Linear-Delivery".into(), delivery_id.into()),
    ]
}

#[test]
fn verifies_raw_signature_and_signed_timestamp_in_both_directions() {
    let body = serde_json::to_vec_pretty(&assignment("delegateId", NOW)).unwrap();
    let headers = signed(&body, DELIVERY_ID);
    assert_eq!(
        verify_delivery(&headers, &body, SECRET, NOW)
            .unwrap()
            .0
            .to_string(),
        DELIVERY_ID
    );
    let compact = serde_json::to_vec(&assignment("delegateId", NOW)).unwrap();
    assert_eq!(
        verify_delivery(&headers, &compact, SECRET, NOW),
        Err(LinearError::Unauthorized)
    );
    assert_eq!(
        verify_delivery(&headers, &body, "different", NOW),
        Err(LinearError::Unauthorized)
    );
    assert_eq!(
        verify_delivery(&headers, &body, SECRET, NOW + 60_001),
        Err(LinearError::Expired)
    );
    assert_eq!(
        verify_delivery(&headers, &body, SECRET, NOW - 60_001),
        Err(LinearError::Expired)
    );
    assert_eq!(
        verify_delivery(&headers[..1], &body, SECRET, NOW),
        Err(LinearError::InvalidPayload)
    );
}

#[test]
fn only_a_matching_assignment_change_normalizes_into_a_request() {
    let id = uuid::Uuid::parse_str(DELIVERY_ID).unwrap();
    for (mode, field, other) in [
        (AuthMode::App, "delegateId", "assigneeId"),
        (AuthMode::ApiKey, "assigneeId", "delegateId"),
    ] {
        let identity = identity(mode);
        let mut payload = assignment(field, NOW);
        let delivery = parse_assignment(id, &payload, &identity).unwrap().unwrap();
        assert_eq!(delivery.actor, "requester");
        assert_eq!(delivery.request.delivery_id, DELIVERY_ID);
        assert_eq!(
            delivery.request.title.as_deref(),
            Some("ENG-42: Fix the build")
        );
        assert_eq!(
            delivery.request.instruction,
            "ENG-42: Fix the build\n\nCheck the regression."
        );
        assert_eq!(
            delivery.request.reply_to.as_deref(),
            payload["url"].as_str()
        );
        assert!(parse_assignment(id, &assignment(other, NOW), &identity)
            .unwrap()
            .is_none());

        for (path, value) in [
            ("/action", json!("remove")),
            ("/type", json!("AgentSessionEvent")),
            ("/organizationId", json!("someone-else")),
            ("/updatedFrom", json!({"title": "Old title"})),
            ("/updatedFrom", json!({(field): "target"})),
        ] {
            let mut ignored = payload.clone();
            *ignored.pointer_mut(path).unwrap() = value;
            assert!(parse_assignment(id, &ignored, &identity).unwrap().is_none());
        }
        payload["data"][field] = json!("another-user");
        assert!(parse_assignment(id, &payload, &identity).unwrap().is_none());
    }
}

#[test]
fn issue_creation_requires_the_connected_assignee_or_delegate() {
    let id = uuid::Uuid::parse_str(DELIVERY_ID).unwrap();
    for (mode, field, other) in [
        (AuthMode::App, "delegateId", "assigneeId"),
        (AuthMode::ApiKey, "assigneeId", "delegateId"),
    ] {
        let identity = identity(mode);
        let mut payload = assigned_at_creation(field, NOW);
        let created = parse_assignment(id, &payload, &identity).unwrap().unwrap();
        let updated = parse_assignment(id, &assignment(field, NOW), &identity)
            .unwrap()
            .unwrap();
        assert_eq!(created.request, updated.request);
        assert_eq!(created.event_key, updated.event_key);
        assert!(
            parse_assignment(id, &assigned_at_creation(other, NOW), &identity)
                .unwrap()
                .is_none()
        );
        payload["data"][field] = json!("another-user");
        assert!(parse_assignment(id, &payload, &identity).unwrap().is_none());
    }
}

#[test]
fn delivery_creates_one_planned_job_and_retries_if_the_workspace_is_unavailable() {
    let db = Database::open_in_memory().unwrap();
    let now = chrono::Utc::now().timestamp_millis() as u64;
    let body = serde_json::to_vec(&assigned_at_creation("delegateId", now)).unwrap();
    let headers = signed(&body, DELIVERY_ID);
    let dispatch = |headers| handle_delivery(&db, "POST", headers, &body).0;
    assert_eq!(dispatch(&headers), 404);

    store::update(&db, |_, settings| {
        settings.enabled = true;
        settings.identity = Some(identity(AuthMode::App));
        settings.webhook_secret = SECRET.into();
        settings.workspace_id = "workspace".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(dispatch(&headers), 503);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_string();
    db.upsert_project(&ProjectRecord {
        id: "project".into(),
        name: "Project".into(),
        root_path: path.clone(),
        is_git_repo: true,
        created_at: 0,
    })
    .unwrap();
    db.upsert_workspace(&WorkspaceRecord {
        id: "workspace".into(),
        project_id: "project".into(),
        name: "Workspace".into(),
        path: path.clone(),
        branch: None,
        is_git_repo: true,
        is_worktree: false,
        shell_profile: None,
        trusted: false,
    })
    .unwrap();
    assert_eq!(dispatch(&headers), 200);
    assert_eq!(dispatch(&headers), 200);
    assert_eq!(
        dispatch(&signed(&body, "17f211a6-f844-42e9-81a1-4a1030f5f3d4")),
        200
    );

    let jobs = db.list_jobs().unwrap();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job.intent.source, "webhook:linear");
    assert_eq!(job.intent.actor, "requester");
    assert_eq!(job.intent.repo_path, path);
    assert_eq!(job.intent.capability, Capability::Worktree);
    assert_eq!(job.status, JobStatus::Planned);
    assert!(!job.plan.may_push);
    assert!(job.panes.is_empty());
}
