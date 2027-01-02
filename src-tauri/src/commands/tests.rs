//! T1 回归只使用临时配置和合成数据；系统凭据读写由隔离的 smoke 测试覆盖。
use super::*;
use crate::{
    error::{ErrorKind, HostKeyInfo},
    hosts::{AuthMethod, ViewMode},
};
use serde_json::json;
use std::{fs, sync::Barrier, thread};

struct Fixture {
    dir: PathBuf,
    app: App,
}

impl Fixture {
    fn new() -> Self {
        let id = new_id().unwrap();
        let dir = std::env::temp_dir().join(format!("vnc-config-{id}"));
        fs::create_dir(&dir).unwrap();
        let app = App {
            hosts: HostList::new(dir.join("hosts.json")),
            known: Arc::new(KnownHosts::new(dir.join("known_hosts.json"))),
            secrets: Arc::new(SecretStore::new(format!("test.{id}"))),
            desktops: Mutex::default(),
            file_windows: Mutex::default(),
            terminals: Registry::default(),
            preferences: JsonFile::new(dir.join("terminal-preferences.json")),
            lifecycle: Lifecycle::default(),
            editing: tokio::sync::Mutex::new(()),
            next_id: AtomicU64::new(1),
        };
        Self { dir, app }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

fn patch(data: serde_json::Value) -> SshHostInput {
    serde_json::from_value(data).unwrap()
}

fn local_host() -> Host {
    patch(json!({"address": " 127.0.0.1 ", "username":" tester "}))
        .merge(None)
        .unwrap()
}

#[test]
fn ssh_validation_does_not_relax_desktop_checks() {
    let mut host = local_host();
    assert_eq!(
        (host.address.as_str(), host.username.as_str()),
        ("127.0.0.1", "tester")
    );
    assert_eq!((host.port, host.vnc_port), (22, 5901));
    assert_eq!(host.vnc_address, "127.0.0.1");
    assert_eq!(host.view_mode, ViewMode::Fit);
    assert!(!host.saved.any());
    host.validate_desktop().unwrap();
    for case in 0..3 {
        let mut invalid = host.clone();
        match case {
            0 => invalid.vnc_port = 0,
            1 => invalid.vnc_address = "invalid".into(),
            _ => invalid.upload_dir = "relative".into(),
        }
        invalid.validate_ssh().unwrap();
        assert!(invalid.validate_desktop().is_err());
    }
    for bad in [
        json!({"port":0}),
        json!({"username":" "}),
        json!({"address":""}),
        json!({"auth":"key"}),
    ] {
        assert!(patch(bad).merge(Some(&host)).is_err());
    }
    host.auth = AuthMethod::Agent;
    host.validate_ssh().unwrap();
    for bad in [
        json!({"vncPort":0}),
        json!({"vncPassword":""}),
        json!({"saved":{}}),
        json!({"sshPassword":""}),
    ] {
        assert!(serde_json::from_value::<SshHostInput>(bad).is_err());
    }
}

#[tokio::test]
async fn legacy_host_round_trips_without_replacing_desktop_or_saved_flags() {
    let fixture = Fixture::new();
    let app = &fixture.app;
    let path = fixture.dir.join("hosts.json");
    let old = json!([{
        "id":"old", "name":"旧桌面", "address":"127.0.0.1", "port":2222,
        "username":"tester", "auth":"password", "vncAddress":"127.0.0.1",
        "vncPort":5912, "uploadDir":"~/资料", "viewMode":"actual",
        "saved":{"sshPassword":true,"vncPassword":true}
    }]);
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let updated = app
        .save_ssh(patch(json!({"id":"old", "name":" 更新 "})))
        .await
        .unwrap();
    assert_eq!(updated.name, "更新");
    assert_eq!(updated.port, 2222);
    assert!(updated.vnc_enabled, "legacy hosts still open desktops");
    assert_eq!(updated.vnc_port, 5912);
    assert_eq!(updated.view_mode, ViewMode::Actual);
    assert_eq!(updated.upload_dir, "~/资料");
    assert!(updated.saved.vnc_password && updated.saved.ssh_password);
    assert!(!updated.saved.passphrase);
    updated.validate_desktop().unwrap();
    // 纯 SSH 操作不能静默丢弃桌面密码，更不能把旧凭据带到另一目标。
    assert!(app
        .save_ssh(patch(json!({"id":"old", "port":22})))
        .await
        .is_err());
    assert!(app.save_ssh(patch(json!({"id":"deleted"}))).await.is_err());
    let reloaded = HostList::new(path).get().unwrap();
    assert_eq!(json!(reloaded), json!([updated]));
}

#[tokio::test]
async fn desktop_toggle_is_per_host_and_does_not_change_connection_identity() {
    let fixture = Fixture::new();
    let app = &fixture.app;
    let mut first = local_host();
    first.id = "first".into();
    first.vnc_port = 5912;
    first.view_mode = ViewMode::Actual;
    first.upload_dir = "~/资料".into();
    first.saved.ssh_password = true;
    first.saved.vnc_password = true;
    let mut second = local_host();
    second.id = "second".into();
    app.hosts
        .update(|list| {
            list.extend([first.clone(), second]);
            Ok(())
        })
        .unwrap();

    let mut disabled = first.clone();
    disabled.vnc_enabled = false;
    disabled.vnc_port = 0;
    disabled.view_mode = ViewMode::Resize;
    disabled.upload_dir = "invalid".into();
    disabled.prepare_save(Some(&first)).unwrap();
    assert!(!disabled.connection_changed(&first));
    assert!(disabled.validate_desktop().is_err());
    disabled.validate_ssh().unwrap();
    app.persist_host(disabled, Some(&first), SecretChanges::default())
        .await
        .unwrap();
    let renamed = app
        .save_ssh(patch(json!({"id":"first", "name":"SSH"})))
        .await
        .unwrap();
    assert!(!renamed.vnc_enabled);
    let disk = HostList::new(fixture.dir.join("hosts.json")).get().unwrap();
    assert!(!disk[0].vnc_enabled && disk[1].vnc_enabled);
    let restored = app
        .save_ssh(patch(json!({"id":"first", "vncEnabled":true})))
        .await
        .unwrap();
    restored.validate_desktop().unwrap();
    assert_eq!(restored.vnc_port, 5912);
    assert_eq!(restored.view_mode, ViewMode::Actual);
    assert_eq!(restored.upload_dir, "~/资料");
    assert!(restored.saved.ssh_password && restored.saved.vnc_password);

    let mut new = patch(json!({"address":"127.0.0.1", "username":"tester", "vncEnabled":false}))
        .merge(None)
        .unwrap();
    assert!(!new.vnc_enabled);
    new.vnc_port = 0;
    new.prepare_save(None).unwrap();
    assert_eq!(new.vnc_port, 5901);
    new.port = 0;
    assert!(new.prepare_save(None).is_err());
}

#[test]
fn identity_changes_invalidate_secrets_but_display_edits_do_not() {
    let old = local_host();
    let mut display = old.clone();
    display.name = "新名称".into();
    display.upload_dir = "~/上传".into();
    display.view_mode = ViewMode::Resize;
    assert!(!display.connection_changed(&old));
    for case in 0..7 {
        let mut next = old.clone();
        match case {
            0 => next.address = "localhost".into(),
            1 => next.port += 1,
            2 => next.username.push('2'),
            3 => next.auth = AuthMethod::Agent,
            4 => next.key_path = "~/test".into(),
            5 => next.vnc_port += 1,
            _ => next.vnc_address = "localhost".into(),
        }
        let mut values = HostSecrets {
            ssh_password: Some(new_id().unwrap()),
            passphrase: Some(new_id().unwrap()),
            vnc_password: Some(new_id().unwrap()),
        };
        SecretChanges::default().apply(&mut values, next.connection_changed(&old));
        assert!(!values.saved().any());
    }
}

#[tokio::test]
async fn editing_and_registration_are_serialized_before_authentication() {
    let fixture = Fixture::new();
    let app = &fixture.app;
    let host = app
        .save_ssh(patch(json!({"address":"127.0.0.1", "username":"tester"})))
        .await
        .unwrap();
    assert!(!host.id.is_empty());
    let edit = app.editing.lock().await;
    let mut saving = Box::pin(app.save_ssh(patch(json!({"id":host.id, "port":2222}))));
    assert!(futures_util::poll!(&mut saving).is_pending());
    let lifetime = CancellationToken::new();
    app.desktops.lock().unwrap().insert(
        "desktop-1".into(),
        Desktop {
            host: host.clone(),
            login: None,
            pending_key: None,
            session: None,
            lifetime: lifetime.clone(),
        },
    );
    drop(edit);
    assert!(saving.await.is_err());
    assert_eq!(app.host(&host.id).unwrap().port, 22);
    app.ensure_closed("unrelated").unwrap();
    app.save_ssh(patch(json!({"id":host.id, "name":"可修改名称"})))
        .await
        .unwrap();
    app.drop_desktop("desktop-1");
    assert!(lifetime.is_cancelled());
    let updated = app
        .save_ssh(patch(json!({"id":host.id, "port":2222})))
        .await
        .unwrap();
    assert_eq!(updated.port, 2222);
}

fn unknown(marker: &str) -> AppError {
    AppError {
        host_key: Some(Box::new(HostKeyInfo {
            algorithm: "fixture".into(),
            fingerprint: format!("fingerprint-{marker}"),
            key: format!("test-public-key-{marker}"),
            previous: None,
        })),
        ..AppError::new(ErrorKind::HostKeyUnknown, "首次连接")
    }
}

#[test]
fn only_matching_first_use_challenges_can_be_confirmed() {
    let fixture = Fixture::new();
    let known = &fixture.app.known;
    let host = local_host();
    let mut failure = unknown("a");
    assert!(json!(failure)["hostKey"].get("key").is_none());
    let pending = HostKeyChallenge::from_failure(&host, &failure).unwrap();
    assert!(pending.confirm(known, "fingerprint-b").is_err());
    failure.kind = ErrorKind::HostKeyChanged;
    assert!(HostKeyChallenge::from_failure(&host, &failure).is_none());
    assert!(known.get().unwrap().is_empty());
}

#[test]
fn concurrent_fingerprint_confirmations_cannot_overwrite_one_another() {
    let fixture = Fixture::new();
    let known = &fixture.app.known;
    let host = local_host();
    let barrier = Barrier::new(2);
    let results = thread::scope(|scope| {
        let attempts = ["a", "b"].map(|marker| {
            let challenge = HostKeyChallenge::from_failure(&host, &unknown(marker)).unwrap();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                challenge.confirm(known, &format!("fingerprint-{marker}"))
            })
        });
        attempts.map(|attempt| attempt.join().unwrap())
    });
    let winner = match results {
        [Ok(()), Err(e)] if e.kind == ErrorKind::HostKeyChanged => "a",
        [Err(e), Ok(())] if e.kind == ErrorKind::HostKeyChanged => "b",
        _ => panic!("不同公钥只能有一个通过"),
    };
    let disk = KnownHosts::new(fixture.dir.join("known_hosts.json"));
    assert_eq!(
        disk.get().unwrap()[&host.endpoint()],
        format!("test-public-key-{winner}")
    );
    HostKeyChallenge::from_failure(&host, &unknown(winner))
        .unwrap()
        .confirm(known, &format!("fingerprint-{winner}"))
        .unwrap();
}

#[test]
fn file_reauthentication_keeps_the_queue_and_does_not_open_a_connection() {
    let fixture = Fixture::new();
    let known = &fixture.app.known;
    let mut files = FileContext::new(local_host(), SshCredentials::Password(None), known.clone());
    let queue = files.transfers.clone();
    let previous = files.remote.clone();
    files.reauthenticate(local_host(), SshCredentials::Password(None), known.clone());
    assert!(Arc::ptr_eq(&queue, &files.transfers));
    assert!(!Arc::ptr_eq(&previous, &files.remote));
    assert_eq!(queue.active_count(), 0);
}

#[tokio::test]
async fn standalone_files_lock_identity_and_own_their_queue_until_destroyed() {
    let fixture = Fixture::new();
    let app = &fixture.app;
    let host = app
        .save_ssh(patch(json!({"address":"127.0.0.1", "username":"tester"})))
        .await
        .unwrap();
    let entry = file_window::FileWindow::new(host.clone(), None).unwrap();
    app.file_windows
        .lock()
        .unwrap()
        .insert("files-7".into(), entry);
    assert!(app.has_sessions() && app.terminals.is_empty());
    assert!(app.ensure_closed(&host.id).is_err());
    assert!(app.with_files("files-7", None, |_| ()).is_err());
    let files = FileContext::new(host.clone(), SshCredentials::Agent, app.known.clone());
    let lifetime = files.lifetime.clone();
    app.file_window("files-7", |w| {
        w.context = Some(files);
        Ok(())
    })
    .unwrap();
    assert!(app.with_files("files-7", None, |_| ()).is_ok());
    for (label, tab) in [
        ("files-7", Some("tab-7")),
        ("files-8", None),
        ("terminal-7", None),
        ("main", None),
    ] {
        assert!(app.with_files(label, tab, |_| ()).is_err());
    }
    assert_eq!(app.activity(None), Activity::default());
    app.drop_file_window("files-7");
    assert!(lifetime.is_cancelled());
    assert!(!app.has_sessions());
    app.ensure_closed(&host.id).unwrap();
}

#[test]
fn appearance_round_trip_is_independent_of_host_files() {
    let fixture = Fixture::new();
    let path = fixture.dir.join("terminal-preferences.json");
    let custom: Preferences =
        serde_json::from_value(json!({"theme":"light","fontSize":18})).unwrap();
    fixture
        .app
        .preferences
        .update(|p| {
            *p = custom;
            Ok(())
        })
        .unwrap();
    assert_eq!(JsonFile::<Preferences>::new(path).get().unwrap(), custom);
    assert!(!fixture.dir.join("hosts.json").exists());
    assert!(!fixture.dir.join("known_hosts.json").exists());
}
