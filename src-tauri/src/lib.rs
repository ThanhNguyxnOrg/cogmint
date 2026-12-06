pub mod adapters;
pub mod agent;
pub mod automations;
mod recurring;
pub mod commands;
pub mod db;
#[cfg(desktop)]
mod design_preview;
pub mod editor;
pub mod error;
pub mod git;
pub mod google;
pub mod harness;
pub mod ingest;
pub mod jobs;
mod plugins;
pub mod quota;
pub mod pty;
pub mod repomap;
pub mod remote;
pub mod trust;
pub mod usage;
pub mod watcher;
mod workspace_file;

use tauri::Manager;

fn app_invoke_handler(
    handler: impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool,
) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool {
    move |invoke| {
        if invoke.message.webview_ref().label().starts_with("design-preview-") {
            invoke.resolver.reject("Design previews cannot invoke app commands.");
            return true;
        }
        handler(invoke)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("failed to resolve OS app data directory");
            let db_path = data_dir.join("cogmint.db");
            let database = db::Database::open(&db_path).expect("failed to initialize SQLite DB");
            app.manage(database);
            app.manage(plugins::PluginManager::new(
                dirs::data_dir().map(|dir| dir.join("cogmint/plugins")),
            ));
            app.manage(google::GoogleConnectors::new()?);
            google::start(app.handle().clone());
            app.manage(commands::job_cmds::job_plan_limit());
            app.manage(commands::dictation_cmds::Recorder::default());
            app.manage(adapters::github_app::GitHubApp::default());
            let port = std::env::var("COGMINT_WEBHOOK_PORT").ok()
                .and_then(|value| value.parse::<u16>().ok())
                .unwrap_or(ingest::server::DEFAULT_WEBHOOK_PORT);
            match ingest::server::bind_webhook_listener("127.0.0.1", port)
                .and_then(|(listener, _)| ingest::server::spawn_webhook_server(&db_path, listener))
            {
                Ok(server) => { app.manage(server); }
                Err(err) => eprintln!("Cogmint webhook intake unavailable: {err}"),
            }
            let pty = pty::PtyManager::new();
            let drafts = remote::draft_bridge::DraftBridge::new(db_path.clone());
            app.manage(remote::transport::PhoneListener::new(db_path, pty.clone(), drafts.queue()));
            app.manage(pty);
            app.manage(drafts);
            app.manage(watcher::WorkspaceWatcher::new());
            Ok(())
        })
        .invoke_handler(app_invoke_handler(tauri::generate_handler![
            plugins::plugin_catalog,
            plugins::list_plugins,
            plugins::review_plugin,
            plugins::review_dev_plugin,
            plugins::install_plugin,
            plugins::set_plugin_grants,
            plugins::set_plugin_enabled,
            plugins::uninstall_plugin,
            commands::dictation_cmds::start_dictation,
            commands::dictation_cmds::stop_dictation,
            commands::dictation_cmds::cancel_dictation,
            #[cfg(desktop)]
            design_preview::open_design_preview,
            #[cfg(desktop)]
            design_preview::place_design_preview,
            #[cfg(desktop)]
            design_preview::close_design_preview,
            #[cfg(desktop)]
            design_preview::update_design_preview,
            commands::pty_cmds::spawn_pane_pty,
            commands::slack_cmds::get_slack_settings,
            commands::slack_cmds::save_slack_settings,
            commands::telegram_cmds::get_telegram_settings,
            commands::github_cmds::get_github_settings,
            commands::github_cmds::save_github_settings,
            commands::telegram_cmds::save_telegram_settings,
            commands::reply_cmds::send_test_reply,
            commands::discord_cmds::get_discord_settings,
            commands::discord_cmds::save_discord_settings,
            commands::repomap_cmds::generate_repo_map,
            commands::pty_cmds::write_pty,
            commands::pty_cmds::resize_pty,
            commands::pty_cmds::kill_pty,
            commands::pty_cmds::detect_shells,
            commands::pty_cmds::list_wsl_distros,
            commands::harness_cmds::list_harnesses,
            commands::harness_cmds::detect_ambient_key,
            commands::harness_cmds::upsert_custom_harness,
            commands::loose_ends_cmds::scan_loose_ends,
            commands::loose_ends_cmds::list_loose_ends,
            commands::loose_ends_cmds::resolve_loose_end,
            commands::policy_cmds::save_approval_policy,
            commands::policy_cmds::load_approval_policies,
            commands::policy_cmds::list_approval_events,
            commands::harness_cmds::delete_custom_harness,
            commands::harness_cmds::resolve_resume_session,
            commands::harness_cmds::list_harness_auth_profiles,
            commands::harness_cmds::save_harness_auth_profile,
            commands::harness_cmds::clear_harness_auth_profile,
            commands::preset_cmds::list_session_presets,
            commands::preset_cmds::upsert_session_preset,
            commands::preset_cmds::delete_session_preset,
            commands::git_cmds::get_git_status,
            commands::git_cmds::get_file_diff,
            commands::git_cmds::stage_files,
            commands::git_cmds::unstage_files,
            commands::git_cmds::commit_changes,
            commands::git_cmds::get_merge_preview,
            commands::workspace_cmds::register_project,
            commands::workspace_cmds::import_workspace_file,
            commands::workspace_cmds::delete_project,
            commands::workspace_cmds::list_workspaces,
            commands::workspace_cmds::list_trusted_workspaces,
            commands::workspace_cmds::trust_workspace,
            commands::workspace_cmds::revoke_workspace_trust,
            commands::workspace_cmds::revoke_trusted_path,
            commands::workspace_cmds::create_worktree,
            commands::workspace_cmds::remove_worktree,
            commands::workspace_cmds::watch_workspace,
            commands::workspace_cmds::unwatch_workspace,
            commands::workspace_cmds::save_workspace_layout,
            commands::workspace_cmds::load_workspace_journal,
            commands::workspace_cmds::mark_boot_clean,
            commands::automation_cmds::save_automation,
            commands::automation_cmds::list_automations,
            commands::ingest_cmds::list_webhook_sources,
            commands::ingest_cmds::save_webhook_source,
            commands::ingest_cmds::set_webhook_source_enabled,
            commands::ingest_cmds::delete_webhook_source,
            commands::ingest_cmds::list_webhook_deliveries,
            commands::ingest_cmds::webhook_port,
            google::list_google_connectors,
            google::connect_google,
            google::save_google_connector,
            google::disconnect_google,
            adapters::linear::commands::get_linear_settings,
            adapters::linear::commands::save_linear_settings,
            adapters::linear::commands::connect_linear_oauth,
            adapters::linear::commands::connect_linear_api_key,
            adapters::linear::commands::disconnect_linear,
            commands::job_cmds::plan_job_from_delivery,
            commands::job_cmds::list_jobs,
            commands::job_cmds::set_job_status,
            commands::job_cmds::resend_job_reply,
            commands::job_cmds::delete_job,
            commands::quota_cmds::save_quota_plan,
            commands::quota_cmds::delete_quota_plan,
            commands::quota_cmds::quota_status,
            commands::automation_cmds::list_automation_harnesses,
            commands::automation_cmds::delete_automation,
            commands::automation_cmds::claim_due_automations,
            recurring::list_recurring_templates,
            recurring::save_recurring_template,
            commands::agent_cmds::list_acp_agents,
            commands::remote_cmds::start_pairing,
            commands::remote_cmds::redeem_pairing,
            commands::remote_cmds::list_devices,
            commands::remote_cmds::revoke_device,
            commands::remote_cmds::delete_device,
            commands::remote_cmds::pairing_ttl_secs,
            commands::remote_cmds::phone_listener_url,
            commands::remote_cmds::start_phone_listener,
            commands::remote_cmds::stop_phone_listener,
            commands::remote_cmds::draft_bridge_enabled,
            commands::remote_cmds::set_draft_bridge_enabled,
            commands::remote_cmds::list_prompt_drafts,
            commands::remote_cmds::send_draft_reply,
            commands::remote_cmds::dismiss_prompt_draft,
            commands::agent_cmds::list_mcp_tools,
            commands::editor_cmds::open_in_editor,
            commands::editor_cmds::open_in_editor_auto,
            commands::editor_cmds::detect_editors,
            commands::usage_cmds::list_session_events,
            commands::usage_cmds::list_session_attribution,
            commands::usage_cmds::get_usage_summary,
            commands::usage_cmds::list_pricing,
            commands::usage_cmds::refresh_pricing,
            commands::usage_cmds::set_pricing_override,
        ]))
        .build(tauri::generate_context!())
        .expect("error while building COGMINT")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(recorder) = app_handle.try_state::<commands::dictation_cmds::Recorder>() {
                    recorder.shutdown();
                }
            }
            if matches!(event, tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }) {
                if let Some(pty) = app_handle.try_state::<pty::PtyManager>() {
                    pty.kill_all();
                }
            }
        });
}
