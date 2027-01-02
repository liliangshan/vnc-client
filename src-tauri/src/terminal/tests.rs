use super::*;
use crate::hosts::SshHostInput;
use serde_json::json;

fn tab(id: &str) -> Tab {
    let patch: SshHostInput =
        serde_json::from_value(json!({"address":"127.0.0.1","username":"tester"})).unwrap();
    let mut host = patch.merge(None).unwrap();
    host.id = "same-host".into();
    Tab::new(id.into(), host, None, false)
}

#[test]
fn owner_and_generation_are_both_required() {
    let registry = Registry::default();
    for (window, id) in [("terminal-1", "a"), ("terminal-2", "b")] {
        registry
            .0
            .lock()
            .unwrap()
            .insert(window.into(), TerminalWindow::new(tab(id)));
    }
    let size = Size::checked(80, 24).unwrap();
    let mut start = registry
        .owned("terminal-1", "a", "0", |t| t.begin(size))
        .unwrap();
    assert!(registry.contains_host("same-host"));
    for (window, id, generation) in [
        ("terminal-2", "a", "1"),
        ("terminal-1", "b", "1"),
        ("desktop-1", "a", "1"),
        ("terminal-1", "a", "0"),
        ("terminal-1", "a", "2"),
        ("terminal-1", "a", "01"),
    ] {
        assert!(registry
            .owned(window, id, generation, |_| -> Result<()> {
                panic!("wrong owner")
            })
            .is_err());
    }
    registry
        .owned("terminal-1", "a", "1", |t| {
            assert!(t.begin(size).is_err());
            let shell = t.shell()?;
            assert!(shell.write(Write::Keys(vec![1])).is_err());
            shell.online = true;
            assert!(shell.write(Write::Keys(vec![0; 4097])).is_err());
            for i in 0..16 {
                let _sent = shell.write(Write::Keys(vec![i]))?;
            }
            assert!(shell.write(Write::Keys(vec![17])).is_err());
            Ok(())
        })
        .unwrap();
    for i in 0..16 {
        assert_eq!(start.input.try_recv().unwrap().bytes, vec![i]);
    }
    registry.remove("terminal-2");
    assert!(!start.cancel.is_cancelled());
    registry.remove("terminal-1");
    assert!(start.cancel.is_cancelled());
    assert!(!registry.contains_host("same-host"));
}

#[test]
fn pending_challenges_are_one_time_and_invalidated_on_close() {
    let mut tab = tab("a");
    let start = tab.begin(Size::checked(80, 24).unwrap()).unwrap();
    let (reply, mut rx) = oneshot::channel();
    let s = tab.shell().unwrap();
    s.pending = Some(Pending {
        id: "1".into(),
        trust: true,
        reply,
    });
    assert!(s.answer("old", Answer::Cancel).is_err());
    assert!(s
        .answer(
            "1",
            Answer::Secret {
                value: String::new(),
                remember: false
            }
        )
        .is_err());
    s.answer("1", Answer::Cancel).unwrap();
    assert!(s.answer("1", Answer::Cancel).is_err());
    assert!(matches!(rx.try_recv(), Ok(Answer::Cancel)));
    let (reply, mut rx) = oneshot::channel();
    s.pending = Some(Pending {
        id: "2".into(),
        trust: false,
        reply,
    });
    drop(tab);
    assert!(start.cancel.is_cancelled());
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn sizes_and_login_are_restricted() {
    for (cols, rows) in [(0, 0), (1, 24), (80, 0), (1001, 24), (80, 501)] {
        assert!(Size::checked(cols, rows).is_err());
    }
    for (cols, rows) in [(2, 1), (1000, 500)] {
        Size::checked(cols, rows).unwrap();
    }
    assert!(serde_json::from_value::<crate::commands::auth::Login>(
        json!({"vncPassword":"", "remember":false})
    )
    .is_err());
    assert!(serde_json::from_value::<Answer>(
        json!({"kind":"secret","value":"", "field":"vncPassword", "remember":false})
    )
    .is_err());
}

#[tokio::test]
async fn inactive_tab_only_consumes_output_and_close_is_scoped() {
    let registry = Registry::default();
    let mut win = TerminalWindow::new(tab("a"));
    let lifetime = win.lifetime.clone();
    let size = Size::checked(80, 24).unwrap();
    let first = win.tab("a").unwrap().begin(size).unwrap();
    win.tab("a").unwrap().shell().unwrap().online = true;
    win.add(tab("b"));
    let second = win.tab("b").unwrap().begin(size).unwrap();
    win.tab("b").unwrap().shell().unwrap().online = true;
    registry.0.lock().unwrap().insert("terminal-1".into(), win);
    assert_eq!(registry.sessions().len(), 2);
    assert!(registry
        .write("terminal-1", "a", "1", Write::Keys(vec![1]))
        .is_err());
    let seq = first.output.issue(20).await.unwrap();
    registry
        .owned("terminal-1", "a", "1", |tab| tab.shell()?.output.ack(seq))
        .unwrap();
    first.output.drained().await.unwrap();
    registry
        .window("terminal-1", |win| win.activate("a"))
        .unwrap();
    assert!(registry
        .write("terminal-1", "a", "1", Write::Keys(vec![1]))
        .is_ok());
    assert!(registry
        .write("terminal-1", "b", "1", Write::Keys(vec![2]))
        .is_err());
    registry
        .window("terminal-1", |win| {
            assert!(win.close("a", "0").is_err());
            win.close("a", "1")?;
            assert_eq!(win.active, "b");
            Ok(())
        })
        .unwrap();
    assert!(first.cancel.is_cancelled());
    assert!(!second.cancel.is_cancelled());
    assert!(!lifetime.is_cancelled());
    registry.remove("terminal-1");
    assert!(lifetime.is_cancelled() && second.cancel.is_cancelled());
}

#[tokio::test]
async fn accepted_paste_is_bound_to_one_writer_across_tab_switches() {
    let registry = Registry::default();
    let mut win = TerminalWindow::new(tab("a"));
    let size = Size::checked(80, 24).unwrap();
    let mut a = win.tab("a").unwrap().begin(size).unwrap();
    win.tab("a").unwrap().shell().unwrap().online = true;
    win.add(tab("b"));
    let mut b = win.tab("b").unwrap().begin(size).unwrap();
    win.tab("b").unwrap().shell().unwrap().online = true;
    win.activate("a").unwrap();
    registry.0.lock().unwrap().insert("terminal-1".into(), win);
    let paste = |id, gen, text| registry.write("terminal-1", id, gen, Write::Paste(text));
    let text = format!("\x1b[200~{}\x1b[201~", "文🌐".repeat(13000));
    assert!(paste("a", "0", text.clone()).is_err());
    assert!(paste("a", "1", String::new()).is_err());
    assert!(paste("a", "1", "x".repeat(MAX_PASTE + 1)).is_err());
    let ack = paste("a", "1", text.clone()).unwrap();
    let input = a.input.try_recv().unwrap();
    assert!(paste("a", "1", "second".into()).is_err());
    registry
        .window("terminal-1", |win| win.activate("b"))
        .unwrap();
    assert!(paste("a", "1", "background".into()).is_err());
    assert_eq!(input.bytes.as_ref(), text.as_bytes());
    assert!(a.input.try_recv().is_err() && b.input.try_recv().is_err());
    input.sent.send(Ok(())).unwrap();
    drop(input.paste_permit);
    ack.await.unwrap().unwrap();
    registry
        .window("terminal-1", |win| win.activate("a"))
        .unwrap();
    assert!(paste("a", "1", "next".into()).is_ok());
}

#[test]
fn reconnect_has_a_fresh_queue_and_rejects_stale_work() {
    let registry = Registry::default();
    let mut win = TerminalWindow::new(tab("a"));
    let size = Size::checked(80, 24).unwrap();
    let t = win.tab("a").unwrap();
    let first = t.begin(size).unwrap();
    t.shell().unwrap().online = true;
    let mut pending = t.shell().unwrap().write(Write::Keys(vec![1])).unwrap();
    t.shell = None;
    assert!(first.cancel.is_cancelled());
    drop(first);
    assert!(matches!(
        pending.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    let mut next = t.begin(size).unwrap();
    assert!(next.input.try_recv().is_err());
    registry.0.lock().unwrap().insert("terminal-1".into(), win);
    assert!(registry
        .owned("terminal-1", "a", "1", |t| {
            t.shell = None;
            Ok(())
        })
        .is_err());
    assert!(registry
        .owned("terminal-1", "a", "2", |t| t.begin(size))
        .is_err());
    assert!(!next.cancel.is_cancelled());
    registry.clear();
    assert!(next.cancel.is_cancelled());
}

#[tokio::test]
async fn file_owner_is_the_tab_not_the_active_shell() {
    let registry = Registry::default();
    let mut win = TerminalWindow::new(tab("a"));
    win.add(tab("b"));
    registry.0.lock().unwrap().insert("terminal-1".into(), win);
    let queue =
        |label: &str, id: &str| registry.with_files(label, id, |files| files.transfers.clone());
    assert!(queue("terminal-1", "a").is_err());
    let known = Arc::new(crate::hosts::KnownHosts::new("unused".into()));
    for id in ["a", "b"] {
        registry
            .owned("terminal-1", id, "0", |tab| {
                tab.files = Some(FileContext::new(
                    tab.host.clone(),
                    SshCredentials::Agent,
                    known.clone(),
                ));
                tab.begin(Size::checked(80, 24)?)?;
                Ok(())
            })
            .unwrap();
    }
    let a = queue("terminal-1", "a").unwrap();
    let b = queue("terminal-1", "b").unwrap();
    assert!(!Arc::ptr_eq(&a, &b));
    assert!(queue("terminal-2", "a").is_err());
    assert!(queue("terminal-1", "absent").is_err());
    let lifetime = registry
        .with_files("terminal-1", "a", |files| files.lifetime.clone())
        .unwrap();
    assert_eq!(registry.activity(None, None).shells, 2);
    registry
        .owned("terminal-1", "a", "1", |tab| {
            tab.shell = None;
            tab.begin(Size::checked(80, 24)?)?;
            Ok(())
        })
        .unwrap();
    assert!(Arc::ptr_eq(&a, &queue("terminal-1", "a").unwrap()));
    assert!(!lifetime.is_cancelled());
    registry
        .window("terminal-1", |win| win.close("a", "2"))
        .unwrap();
    assert!(lifetime.is_cancelled());
    assert!(queue("terminal-1", "a").is_err());
    assert!(Arc::ptr_eq(&b, &queue("terminal-1", "b").unwrap()));
    assert_eq!(registry.activity(Some("terminal-1"), None).shells, 1);
}
