mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{SaveProjectArgs, settings::ProjectSettingsUpdate};
use std::fs;

#[tokio::test]
async fn workspace_lifecycle_is_explicit_and_project_data_is_scoped() {
    let temp = tempfile::tempdir().unwrap();
    let config = support::isolated(temp.path().join("data"));
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    assert!(client.get_workspace().await.unwrap().active.is_none());
    assert!(client.save_project(Default::default()).await.is_err());
    assert!(client.new_project("../bad".into(), None).await.is_err());
    client.new_project("曲目".into(), None).await.unwrap();
    let original = client.get_workspace().await.unwrap().active.unwrap();
    let root = config.join("test-projects/曲目");
    assert_eq!(std::path::Path::new(&original.root), root);
    assert!(root.join("project.humhum").is_file());
    assert!(root.join("history/index.json").is_file());
    assert!(!root.join("project.json").exists());
    assert!(!original.dirty);
    let midi = |path: String| humhum_schema::media::ExportMidiArgs { path };
    let exported = client.export_midi(&midi("take.mid".into())).await.unwrap();
    assert!(exported.path.starts_with("exports/") && exported.path.ends_with("/take.mid"));
    assert!(root.join(&exported.path).is_file());
    let again = client.export_midi(&midi("take.mid".into())).await.unwrap();
    assert_ne!(exported.path, again.path);
    assert!(root.join(again.path).is_file());
    for name in ["../take.mid", "nested/take.mid", "NUL.mid", "wrong.wav"] {
        assert!(client.export_midi(&midi(name.into())).await.is_err());
    }
    assert_eq!(fs::read_dir(root.join("exports")).unwrap().count(), 2);
    for target in [
        root.join("history/take.mid"),
        temp.path().join("missing/take.mid"),
    ] {
        assert!(
            client
                .export_midi(&midi(target.display().to_string()))
                .await
                .is_err()
        );
        assert!(!target.exists());
    }
    let range = Some(humhum_schema::BeatRange {
        start_beat: 0.,
        end_beat: 1.,
    });
    for path in [
        "../master.wav",
        "sub/master.wav",
        "master.mp3",
        "C:/master.wav",
    ] {
        assert!(client.render_and_analyze(range, Some(path)).await.is_err());
    }
    let bounce = client
        .render_and_analyze(range, Some("master.wav"))
        .await
        .unwrap()
        .wav_path
        .unwrap();
    assert!(bounce.starts_with("exports/") && bounce.ends_with("/master.wav"));
    assert!(root.join(&bounce).is_file());
    assert!(!root.join("master.wav").exists());
    let external = temp.path().join("external.mid");
    assert!(
        client
            .export_midi(&midi(external.display().to_string()))
            .await
            .is_err()
    );
    assert!(!external.exists());
    assert!(client.new_project("曲目".into(), None).await.is_err());
    let mut settings = original.settings;
    settings.export.stems = true;
    let update = ProjectSettingsUpdate {
        instance_id: original.instance_id.clone(),
        settings,
    };
    let changed = client.update_project_settings(&update).await.unwrap();
    assert!(changed.active.unwrap().settings.export.stems);
    assert!(client.update_project_settings(&update).await.is_err());
    for file in [
        "agent/sessions/id.json",
        "proposals/id.json",
        ".cache/previews/clip.wav",
        ".recovery/take.wav",
        ".temp/tmp",
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "example").unwrap();
    }
    let copy = temp.path().join("copy");
    let save_as = |p: &std::path::Path| SaveProjectArgs {
        file_path: Some(p.display().to_string()),
        ..Default::default()
    };
    assert!(
        client
            .save_project(save_as(&root.join("nested")))
            .await
            .is_err()
    );
    client.save_project(save_as(&copy)).await.unwrap();
    let saved = client.get_workspace().await.unwrap().active.unwrap();
    assert_ne!(saved.instance_id, original.instance_id);
    assert!(saved.settings.export.stems);
    assert!(copy.join("proposals/id.json").exists());
    assert!(copy.join("agent/sessions/id.json").exists());
    for excluded in ["exports", ".cache", ".recovery", ".temp/tmp"] {
        assert!(!copy.join(excluded).exists());
    }
    assert!(client.update_project_settings(&update).await.is_err());
    assert!(client.close_project().await.unwrap().active.is_none());
    client
        .load_project(root.join("project.humhum").to_str().unwrap())
        .await
        .unwrap();
    let target = temp.path().join("release");
    client
        .save_project(SaveProjectArgs {
            exclude_sessions: true,
            include_exports: true,
            ..save_as(&target)
        })
        .await
        .unwrap();
    assert!(!target.join("agent").exists());
    assert!(target.join(&exported.path).is_file());
    let moved = client.export_midi(&midi("moved.mid".into())).await.unwrap();
    assert!(target.join(&moved.path).is_file());
    assert!(!root.join(&moved.path).exists());
    daemon.shutdown().await;
}

#[tokio::test]
async fn restart_shows_recents_without_opening_and_agent_edits_are_durable() {
    use humhum_schema::Command;
    let temp = tempfile::tempdir().unwrap();
    let config = support::isolated(temp.path().join("data"));
    let start = || DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config.clone()),
        ..Default::default()
    };
    let daemon = start_server(start()).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("one".into(), None).await.unwrap();
    let first = client.get_workspace().await.unwrap().active.unwrap().root;
    client.new_project("two".into(), None).await.unwrap();
    let second = client.get_workspace().await.unwrap().active.unwrap().root;
    client.load_project(&first).await.unwrap();
    let version = client.get_agent_status().await.unwrap().version.unwrap();
    let mut agent = client
        .clone()
        .with_project_binding(version, "script-call".into());
    let rename = |value: &str| Command::SetProjectMeta { name: value.into() };
    let planned = agent
        .execute_command(&rename("First edit"))
        .await
        .unwrap()
        .project_version
        .unwrap();
    agent
        .commit_edit_receipt(&rename("Second edit"), planned)
        .await
        .unwrap();
    client
        .execute_desktop_command(&rename("Manual"), None)
        .await
        .unwrap();
    assert!(client.flush_project_saves().await.unwrap().dirty);
    let restored = client.load_project(&first).await.unwrap();
    assert_eq!(restored.state.name, "Second edit");
    let mut agent = client
        .clone()
        .with_project_binding(restored.project_version.unwrap(), "tool-call".into());
    agent.execute_command(&rename("Third edit")).await.unwrap();
    let saved = client.flush_project_saves().await.unwrap();
    assert!(!saved.dirty);
    assert_eq!(
        saved.instance_id,
        client
            .get_workspace()
            .await
            .unwrap()
            .active
            .unwrap()
            .instance_id
    );
    let last = agent
        .execute_command(&rename("Last edit"))
        .await
        .unwrap()
        .project_version
        .unwrap();
    drop(agent);
    drop(client);
    daemon.shutdown().await;

    let daemon = humhum_daemon::start_server_with_progress(
        start(),
        Some(&|update| {
            use humhum_schema::project_load::ProjectLoadStage;
            assert!(update.project.is_none());
            assert!(!matches!(
                update.progress.stage,
                ProjectLoadStage::ReadingProject | ProjectLoadStage::PreparingPlugins { .. }
            ));
        }),
    )
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let workspace = client.get_workspace().await.unwrap();
    assert!(workspace.active.is_none() && workspace.startup_error.is_none());
    let recent = client
        .get_settings()
        .await
        .unwrap()
        .settings
        .preferences
        .recent_project_paths;
    assert_eq!(recent, [first.clone(), second]);
    let reopened = client.load_project(&first).await.unwrap();
    assert_eq!(reopened.state.name, "Last edit");
    assert_eq!(
        reopened.project_version.unwrap().head_commit,
        last.head_commit
    );
    assert!(reopened.can_undo);
    let previous = client.undo().await.unwrap();
    assert_eq!(previous.state.name, "Third edit");
    client.redo().await.unwrap();
    client.save_project(Default::default()).await.unwrap();
    assert!(!client.get_workspace().await.unwrap().active.unwrap().dirty);
    drop(client);
    daemon.shutdown().await;
}

#[tokio::test]
async fn failed_autosave_keeps_the_edit_until_manual_retry_succeeds() {
    use humhum_schema::Command;
    let temp = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(support::isolated(temp.path().join("data"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("retry".into(), None).await.unwrap();
    let active = client.get_workspace().await.unwrap().active.unwrap();
    let version = client.get_agent_status().await.unwrap().version.unwrap();
    let mut agent = client
        .clone()
        .with_command_guard(version, "agent-call".into());

    // Temporarily make the isolated project destination unwritable even as admin.
    let away = temp.path().join("away");
    fs::rename(&active.root, &away).unwrap();
    fs::write(&active.root, b"occupied").unwrap();
    agent
        .execute_command(&Command::SetProjectMeta {
            name: "Keep this".into(),
        })
        .await
        .unwrap();
    assert!(client.flush_project_saves().await.is_err());
    assert!(client.close_project().await.is_err());
    assert!(client.get_workspace().await.unwrap().active.unwrap().dirty);
    assert_eq!(
        client.get_project_state().await.unwrap().state.name,
        "Keep this"
    );

    fs::remove_file(&active.root).unwrap();
    fs::rename(&away, &active.root).unwrap();
    client.save_project(Default::default()).await.unwrap();
    assert!(!client.flush_project_saves().await.unwrap().dirty);
    client.close_project().await.unwrap();
    let reopened = client.load_project(&active.root).await.unwrap();
    assert_eq!(reopened.state.name, "Keep this");
    drop(agent);
    drop(client);
    daemon.shutdown().await;
}
