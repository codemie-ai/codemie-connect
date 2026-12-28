mod ai;
mod child;
mod commands;
mod error;
mod frame_network;
mod frame_webview2;
mod navigation;
// Public for the integration tests only. Whatever serves a plugin's files must check containment
// again at serve time (`plugins::protocol` does); parsing a manifest is not that check.
#[doc(hidden)]
pub mod plugins;
mod recording;
mod signin_page;
mod state;
mod steps;
mod storage;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod testing;
mod updates;
mod workspace;

use futures_util::future::BoxFuture;
use state::AppState;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::Manager;

/// A second launch brings the running Connect's window forward and ends.
fn single_instance() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Before the window is made on Windows, where a second launch would show one of its own for a
    // moment. A smoke launch must not be handed to a running Connect.
    let first = cfg!(windows)
        && ["CODEMIE_PLUGIN_SMOKE", "CODEMIE_STATUS_SMOKE"]
            .iter()
            .all(|smoke| std::env::var_os(smoke).is_none());
    let builder = if first {
        tauri::Builder::default().plugin(single_instance())
    } else {
        tauri::Builder::default()
    };
    let builder = if !frame_webview2::left_out("key") {
        frame_webview2::invoke_system(builder)
    } else {
        builder
    };
    let mut context = tauri::generate_context!();
    frame_webview2::configure(context.config_mut());
    builder
        // Every webview stays on Connect's own pages; links open in the browser instead.
        .plugin(navigation::guard())
        // Plugin UIs, served to sandboxed frames only (DESIGN 7.3).
        .register_asynchronous_uri_scheme_protocol(
            plugins::protocol::SCHEME,
            plugins::protocol::handle,
        )
        .setup(move |app| {
            plugins::caller::trust_dev_server(app.config());
            // Before single-instance, which would hand a smoke launch to a running Connect.
            commands::smoke::start_plugin_smoke(
                &app.config().identifier,
                &app.package_info().version.to_string(),
            );
            commands::status_smoke::start(
                &app.config().identifier,
                &app.package_info().version.to_string(),
            );
            // Before anything uses Connect's CLI copy: a switch to a new version that stopped
            // half-way or had to wait is finished (Windows).
            let cli_switched_to = commands::runtime::recover_at_launch();
            // PATH injection uses set_var and must run before any plugin starts a thread.
            let resolved = commands::pathman::apply_resolved_shell_path();
            // Capture PATH before injection so detection searches the pre-bundle PATH,
            // minus the dirs whose `codemie` the app itself put there: an earlier
            // launch persisted them, and they are not the user's own CLI.
            let mut own_dirs: Vec<std::path::PathBuf> = Vec::new();
            for base in [
                std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())),
                app.path().resource_dir().ok(),
            ]
            .into_iter()
            .flatten()
            {
                own_dirs.push(base.join("bin"));
                own_dirs.push(base);
            }
            let app_dirs = own_dirs.clone();
            let agents_bin = commands::npm_env::npm_env().bin_dir;
            if !agents_bin.is_empty() {
                own_dirs.push(agents_bin.into());
            }
            let pre_injection_path = commands::handshake::without_dirs(
                &std::env::var("PATH").unwrap_or_default(),
                &own_dirs,
            );

            // Detect a *working* CodeMie CLI before touching PATH ourselves, without running
            // it (EPMCDME-15257): on Windows an npm shim whose script is gone (a half-removed
            // install, an `npm link` to a checkout that moved) is not one, so the app installs
            // and runs its own copy instead of a `codemie` that only crashes.
            let existing_cli_detected =
                commands::handshake::find_working_global_codemie(&pre_injection_path).is_some();
            let broken_global_cli = !existing_cli_detected
                && commands::handshake::probe_global_codemie(
                    &pre_injection_path,
                    &|p: &std::path::Path| p.exists(),
                );

            // Commands run through a login shell, which reads ~/.zprofile again,
            // so the blocks earlier launches wrote must not put the wrong
            // `codemie` first.
            commands::pathman::normalize_persisted_path(existing_cli_detected);

            let bundled_injected = if existing_cli_detected {
                // An earlier launch may have put this app's own bin dir on the
                // login PATH ahead of the user's CLI. Left there, every command
                // would still run the bundled CLI (EPMCDME-15304: an update the
                // user's own 0.15.4 never needed, reported as 0.15.2).
                let path = std::env::var("PATH").unwrap_or_default();
                std::env::set_var("PATH", commands::handshake::without_dirs(&path, &app_dirs));
                // The user's CLI is used, but the tools the app installs still
                // go to ~/.codemie/agents, which terminals must be able to find.
                commands::pathman::persist_agents_bin();
                false
            } else {
                let injected = commands::pathman::inject_bundled_bin_path(app.handle()).is_ok();
                if !injected {
                    // eprintln! is swallowed in a packaged GUI; use log::error! so the
                    // message is captured by the log plugin (debug builds) and any
                    // custom log subscriber wired up before this point.
                    log::error!("inject_bundled_bin_path failed");
                }
                injected
            };

            app.manage(AppState {
                pre_injection_path,
                bundled_injected,
                existing_cli_detected,
                ..AppState::default()
            });
            // Connect's terminal dock: the Claude Code sessions it runs (commands::terminal).
            app.manage(commands::terminal::Terminals::default());
            // Register lifecycle plugins only after all process PATH mutations above.
            if !first {
                app.handle().plugin(single_instance())?;
            }
            app.handle().plugin(tauri_plugin_notification::init())?;
            app.handle().plugin(tauri_plugin_autostart::Builder::new().build())?;
            // The default folder holds the pointer, sign-in data and the locks; the data itself
            // may live in a user-chosen folder it points at (DESIGN 8).
            // A plugin marketplace smoke opens its own fresh data root, never the user's.
            let default_root = if let Some(root) = commands::plugin_smoke::data_root() {
                Some(root.to_path_buf())
            } else if cfg!(debug_assertions) {
                std::env::var_os("CODEMIE_WORKSPACE_TEST_DIR").map(std::path::PathBuf::from)
            } else { None }.unwrap_or(app.path().app_data_dir()?.join("workspace"));
            commands::plugin_smoke::arm_watchdog(app.handle());
            let handle = app.handle().clone();
            let terminals = app.state::<commands::terminal::Terminals>().inner().clone();
            let workspace_state = workspace::startup(&default_root, |paths| {
                // Analytics reads where the dock started its sessions; the private root stays put
                // when the data folder moves.
                terminals.set_launch_log(paths.private.join("terminal-launches.jsonl"));
                workspace::Core::open(handle, paths)
            });
            let core = workspace_state.core.clone();
            let storage_note = workspace_state.core.is_none().then(|| format!(
                "Workspace not opened: data folder {:?} at {} {}",
                workspace_state.resolved.status,
                workspace_state.resolved.data_root.display(),
                workspace_state.error.as_deref().unwrap_or(""),
            ));
            app.manage(workspace_state);
            // Version checks for Connect and the CodeMie CLI on their own schedule. Managed even
            // without a workspace, so `updates_status` always answers; `updates.json` stays in
            // the default folder, never in a data folder the person chose.
            // The schedule's CLI install waits while the window runs a CodeMie operation or
            // Connect's own update runs.
            let busy: updates::Busy = match core.clone() {
                Some(core) => Arc::new(move || core.installer_busy.load(Ordering::SeqCst) || commands::app_updater::update_held()),
                None => Arc::new(commands::app_updater::update_held),
            };
            let updates = updates::Updates::start(
                app.handle(),
                &default_root,
                updates::UpdateDeps {
                    busy,
                    install: Arc::new(|version: String| -> BoxFuture<'static, error::CmdResult<String>> {
                        Box::pin(async move { commands::runtime::install_cli_version(&version).await })
                    }),
                    // One OS notification per new version while notifications are on, outside focus
                    // and quiet hours; a click opens Inbox → Decisions.
                    notify: updates::notifier(
                        {
                            let core = core.clone();
                            move || core.as_ref().and_then(|c| c.repo().ok()).and_then(|r| r.settings().ok()).is_some_and(|s| updates::notices_allowed(&s, workspace::models::now()))
                        },
                        {
                            use tauri_plugin_notification::NotificationExt;
                            let app = app.handle().clone();
                            move |n: &updates::Notice| app.notification().builder().title(&n.title).body(n.body).extra("route", n.route).show().is_ok()
                        },
                    ),
                    manifest_url: commands::app_updater::get_manifest_url(),
                    registry_url: commands::runtime::REGISTRY_LATEST.to_string(),
                    http: updates::http_client(),
                    own_cli: existing_cli_detected,
                    version_cmd: "codemie --version".to_string(),
                    team: Arc::new(commands::app_updater::running_team_id),
                },
            );
            match cli_switched_to {
                Some(Ok(version)) => updates.record_cli(version),
                // Still in use: the schedule tries again at each tick, and the window hears why.
                Some(Err(crate::error::InstallerError::SwitchPending { version, message })) => {
                    updates.switch_waits(version, message)
                }
                _ => {}
            }
            app.manage(updates);
            // Earlier updates' CLI and Node folders are removed once, at launch.
            tauri::async_runtime::spawn(commands::runtime::remove_stale_at_launch());
            // Plugins start after Core, with the data folder it opened (DESIGN 7.2).
            if let Some(core) = &core {
                app.manage(plugins::manager::PluginManager::start(app.handle(), core));
                // The meeting recorder watches Teams calls; idle unless a plugin turns it on.
                let recorder = recording::Recorder::new(core.clone());
                core.set_recorder(&recorder);
                recorder.set_capture(recording::Capture {
                    root: core.paths.data.clone(),
                    open: Box::new(recording::capture::system_sources),
                    open_any: Box::new(recording::capture::any_sources),
                });
                // Which other apps hold the microphone: an any-call part ends after they let go.
                recorder.set_mic_apps(Box::new(recording::detect::mic_apps));
                // Speech on this computer, from the models downloaded into the data folder.
                let models = recording::speech::models::models_dir(&core.paths.data);
                recorder.set_transcriber(Box::new(move || {
                    recording::speech::Transcriber::nemo(&models)
                }));
                // Before the watcher: a crash's parts are repaired and closed first, and Record
                // waits for it.
                let (watched, at_start) = (recorder.clone(), core.clone());
                recorder.recovering();
                let spawned = std::thread::Builder::new()
                    .name("recorder-recover".into())
                    .spawn(move || {
                        // Done when the thread ends, a panic's included.
                        struct Recovered(Arc<recording::Recorder>);
                        impl Drop for Recovered {
                            fn drop(&mut self) {
                                self.0.recovered();
                            }
                        }
                        let recovered = Recovered(watched.clone());
                        recording::capture::priority::lower_current_thread();
                        let parts = recording::capture::recover(&at_start.paths.data);
                        match at_start.close_left_parts() {
                            Ok(n) => log::info!(
                                "recording: {} part(s) to transcribe, {n} left open by a crash",
                                parts.len()
                            ),
                            Err(e) => log::warn!("recording: parts left open weren't closed: {e:?}"),
                        }
                        // Their final passes queue on the speech thread (which waits while the
                        // feature is off).
                        match at_start.parts_to_transcribe(&parts) {
                            Ok(found) => {
                                // The rest still `transcribing` (a pass stopped late) settle.
                                if let Err(e) = at_start.settle_parts(&found) {
                                    log::warn!("recording: parts weren't settled: {e:?}");
                                }
                                for (stamp, meeting_id) in found {
                                    watched.transcribe(stamp, meeting_id);
                                }
                            }
                            Err(e) => log::warn!("recording: parts weren't queued: {e:?}"),
                        }
                        drop(recovered);
                        recording::watch::start(watched, recording::detect::system());
                    });
                if let Err(e) = spawned {
                    recorder.recovered();
                    log::warn!("recording: the recorder didn't start: {e}");
                }
                app.manage(recorder);
            }
            commands::status_smoke::arm(app.handle());
            workspace::setup_tray(app)?;
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        // The default keeps one 40 KB file, about two hours: a plugin fault
                        // from the night before was gone by morning.
                        .max_file_size(5_000_000)
                        .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(2))
                        .build(),
                )?;
            }
            commands::logger::write_line("=== CodeMie Installer session started ===", "dim");
            if let Some(note) = storage_note {
                commands::logger::write_line(note.trim_end(), "error");
            }
            if existing_cli_detected {
                commands::logger::write_line(
                    "Existing CodeMie CLI detected on PATH — using it instead of installing the bundled CLI.",
                    "info",
                );
            } else if broken_global_cli {
                commands::logger::write_line(
                    "A CodeMie CLI on PATH can't start (its script is missing) — using Connect's own copy instead.",
                    "info",
                );
            }
            commands::logger::write_line(&format!("Resolved PATH: {resolved}"), "dim");
            Ok(())
        })
        .on_window_event(|window, event| {
            // The meeting popup is its own window: none of the main window's rules below apply.
            if window.label() == workspace::meeting_alert::LABEL {
                if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                    workspace::meeting_alert::window_closed(window);
                }
                return;
            }
            if matches!(event,tauri::WindowEvent::Moved(_)|tauri::WindowEvent::Resized(_)) {
                if let Some(state)=window.try_state::<workspace::WorkspaceState>(){if let Some(core)=&state.core{workspace::geometry::save(window,&core.paths.private);}}
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if let Some(state) = window.try_state::<workspace::WorkspaceState>() {
                    if let Some(core) = &state.core {
                        // Background on: the window hides, also while something holds Connect open.
                        // An installed update closes the window as it quits, even with background on.
                        if !core.quitting_for_update.load(std::sync::atomic::Ordering::Relaxed) && core.repo().ok().and_then(|r| r.settings().ok()).is_some_and(|s| s.background) {
                            api.prevent_close(); let _ = window.hide();
                        } else if !core.may_exit() {
                            api.prevent_close(); core.emit("workspace:quit-request");
                        } else {
                            // Background off: Connect quits with its window, as the tray's Quit does,
                            // also while the meeting popup's window is open.
                            window.app_handle().exit(0);
                        }
                    }
                }
            }
        })
        // No app command runs while the window shows anything but Connect's own page.
        .invoke_handler(plugins::caller::app_page_only(tauri::generate_handler![
            commands::runner::run_capture,
            commands::runner::run_fresh_env,
            commands::runner::run_stream,
            commands::runtime::runtime_ready,
            commands::runtime::ensure_runtime,
            commands::runtime::update_cli,
            commands::pathman::persist_to_zprofile,
            commands::pathman::augment_path,
            commands::inspector::check_git,
            commands::inspector::check_node,
            commands::inspector::check_npm,
            commands::inspector::check_codemie,
            commands::inspector::check_profile_status,
            commands::handshake::check_handshake_state,
            commands::inspector::git_binary_path,
            commands::inspector::node_binary_path,
            commands::codemie_config::read_codemie_config,
            commands::codemie_config::read_codemie_profiles,
            commands::codemie_server::codemie_url_check,
            commands::codemie_server::codemie_org_defaults,
            commands::codemie_apps::codemie_app_states,
            commands::terminal_launch::pick_project_folder,
            commands::terminal_launch::open_agent_in_terminal,
            commands::terminal_launch::open_app_download,
            commands::terminal::terminal_list,
            commands::terminal::terminal_input,
            commands::terminal::terminal_resize,
            commands::terminal::terminal_restart,
            commands::terminal::terminal_close,
            commands::terminal::terminal_move_out,
            commands::terminal::terminal_open_agent,
            commands::terminal::terminal_open_link,
            commands::installer::get_platform_info,
            commands::installer::temp_dir,
            commands::installer::latest_lts_node_version,
            commands::downloader::download_file,
            commands::pty::spawn_pty,
            commands::pty::pty_input,
            commands::pty::pty_resize,
            commands::pty::pty_kill,
            #[cfg(windows)]
            commands::pty::spawn_external_ps,
            commands::logger::log_line,
            commands::logger::open_log,
            commands::logger::open_cli_debug_log,
            commands::window::set_window_height,
            commands::window::close_app,
            commands::smoke::smoke_mode,
            commands::smoke::smoke_emit,
            commands::smoke::smoke_plugin_report,
            commands::smoke_network::smoke_network,
            commands::smoke_webview2::smoke_webview2,
            commands::smoke_webview2::smoke_devtools,
            commands::smoke_webview2::smoke_popup,
            commands::smoke_webview2::smoke_keys,
            commands::smoke_webview2::smoke_picture,
            commands::plugin_smoke::smoke_plugins_state,
            commands::plugin_smoke::smoke_plugins_report,
            commands::status_smoke::smoke_status_facts,
            commands::status_smoke::smoke_status_discard,
            commands::status_smoke::smoke_status_report,
            steps::get_steps,
            steps::get_logo_path,
            commands::app_updater::check_for_update,
            commands::app_updater::download_and_install,
            commands::app_updater::restart_app,
            commands::app_updater::get_app_version,
            updates::updates_status,
            updates::updates_check,
            updates::updates_defer,
            workspace::workspace_request,
            workspace::workspace_installer_busy,
            workspace::meeting_alert::meeting_alert_state,
            workspace::meeting_alert::meeting_alert_act,
            workspace::meeting_alert::meeting_alert_fit,
            storage::commands::storage_status,
            storage::commands::data_location_use_default,
            storage::commands::app_relaunch,
            storage::commands::data_location_get,
            storage::commands::data_location_check,
            storage::commands::data_location_change,
            storage::commands::data_location_remove_old,
            storage::commands::data_location_reveal,
            storage::commands::data_location_pick,
            storage::commands::meetings_root_pick,
            plugins::commands::plugins_request,
            plugins::commands::plugin_call,
        ]))
        .build(context)
        .expect("error while building tauri application")
        .run(|app,event|{
            // Quitting ends the dock's sessions, as closing Terminal.app does, and any plugin scripts.
            if matches!(event,tauri::RunEvent::Exit) {
                // A recording going closes (reason `quit`) while plugins still hear it.
                if let Some(r)=app.try_state::<Arc<recording::Recorder>>(){r.quit();}
                if let Some(t)=app.try_state::<commands::terminal::Terminals>(){t.close_all();}
                if let Some(m)=app.try_state::<Arc<plugins::manager::PluginManager>>(){m.services().scripts.kill_all();}
                // Windows: an update's installer starts now, once nothing can keep Connect open.
                #[cfg(windows)]
                commands::app_updater::run_pending_installer();
            }
            if let tauri::RunEvent::ExitRequested{api,..}=event {
                if let Some(state)=app.try_state::<workspace::WorkspaceState>(){if let Some(core)=&state.core{
                    // `exit_allowed`: a CodeMie operation or a running update holds Connect open; an
                    // installed update lets it quit once nothing else runs.
                    if !core.may_exit(){api.prevent_exit();core.emit("workspace:quit-request");workspace::show_main(app);}
                    else{core.stop_background();}
                }}
            }
        });
}
