//! What the page is told of an installed skill, and when.
use super::*;
use futures_util::FutureExt;

async fn check(w: &World) -> String {
    let list = call(&w.env, "skills.installed", json!({"check": true})).await;
    list.unwrap()[0]["state"].as_str().unwrap().to_string()
}

/// As after a new start of Connect, which has compared nothing yet.
fn started(w: &World) {
    lock(&w.env.services.codemie.install.compared).clear();
}

/// “Up to date” is only said of a skill that was compared.
#[tokio::test]
async fn nobody_says_ok_who_has_not_compared() {
    let w = world().await;
    w.tides();
    // What was just fetched is what CodeMie has.
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    assert_eq!(w.state().await, "ok");
    started(&w);
    assert_eq!(w.state().await, "unknown");
    // Compared by its date alone, or file by file.
    assert_eq!(check(&w).await, "ok");
    assert_eq!(w.state().await, "ok");
    started(&w);
    w.tides();
    assert_eq!(check(&w).await, "ok");

    // The server is unwell, another one, or nobody is signed in.
    started(&w);
    w.down.store(true, Ordering::SeqCst);
    assert_eq!(check(&w).await, "unknown");
    w.down.store(false, Ordering::SeqCst);
    let c = &w.env.services.codemie;
    let other = world().await;
    other.tides();
    c.save(account(&other.server, "mira")).unwrap();
    assert_eq!(check(&w).await, "unknown");
    c.sign_out().unwrap();
    assert_eq!(check(&w).await, "unknown");
    // What was changed here is seen without a server, and so is what isn't there.
    write(w.claude("tides").join("docs/guide.md"), "mine");
    assert_eq!(w.state().await, "edited");
    std::fs::remove_dir_all(w.home.join(".claude")).unwrap();
    std::fs::remove_dir_all(w.home.join(".copilot")).unwrap();
    assert_eq!(w.state().await, "missing");
    // Signed in again, it is asked again.
    c.save(account(&w.server, "mira")).unwrap();
    let (token, _) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
    w.says(&token, json!(true)).await.unwrap();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    assert_eq!(check(&w).await, "ok");
}

/// An update that was found stays known, and one that is made is compared.
#[tokio::test]
async fn a_known_update_stays_known() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.has("s-1", "tides", "New.\n", &[]);
    assert_eq!(check(&w).await, "update");
    started(&w);
    assert_eq!(w.state().await, "update");
    let update = async || asked(w.asks("skills.update", w.key().await).await, "skill_update");
    let (token, _) = update().await;
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(w.state().await, "ok");
    // Asked for an update when there is none, that is an answer too.
    started(&w);
    let list = call(&w.env, "skills.update", w.key().await).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
}

/// One that can't be installed any more can't be called up to date either.
#[tokio::test]
async fn a_copy_that_cannot_be_judged_is_unknown() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let long = "a ".repeat(128 * 1024);
    for text in ["Now: !`date`", &long] {
        w.tides();
        assert_eq!(check(&w).await, "ok");
        w.has("s-1", "tides", text, &[]);
        assert_eq!(check(&w).await, "unknown");
        assert_eq!(w.state().await, "unknown");
    }
    // An update that was known is still there to be asked for.
    w.has("s-1", "tides", "New.\n", &[]);
    assert_eq!(check(&w).await, "update");
    w.has("s-1", "tides", &long, &[]);
    assert_eq!(check(&w).await, "update");
}

/// A server that has enough of the questions says nothing of the skill.
#[tokio::test]
async fn a_question_that_is_refused_changes_nothing() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    for status in [400, 413, 422, 429] {
        lock(&w.kept).refuses = Some(status);
        assert_eq!(check(&w).await, "ok", "{status}");
        lock(&w.kept).refuses = None;
    }
    // It isn't compared by that either.
    started(&w);
    lock(&w.kept).refuses = Some(429);
    assert_eq!(check(&w).await, "unknown");
}

/// Somebody else signs in while the list is compared: what that account doesn't see says nothing.
#[tokio::test]
async fn another_account_takes_no_known_update_away() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.has("s-1", "tides", "New.\n", &[]);
    assert_eq!(check(&w).await, "update");
    lock(&w.kept).skills.remove("s-1");
    let c = &w.env.services.codemie;
    let mut checking = std::pin::pin!(check(&w));
    {
        // It has begun, and waits for the list.
        let _list = lock(&c.install.disk);
        assert!(checking.as_mut().now_or_never().is_none());
        assert!(c.install.checking.try_lock().is_err());
        c.save(account(&w.server, "noor")).unwrap();
    }
    assert_eq!(checking.await, "update");
}

/// A folder Connect may not look into isn't gone.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_is_shut_is_not_missing() {
    use std::os::unix::fs::PermissionsExt;
    for shut in [".claude", ".claude/skills", ".claude/skills/tides"] {
        let w = world().await;
        w.tides();
        w.puts("s-1", "tides", "both", "project").await.unwrap();
        let key = w.key().await;
        let at = w.project.join(shut);
        let set = |mode| std::fs::set_permissions(&at, PermissionsExt::from_mode(mode)).unwrap();
        w.has("s-1", "tides", "New.\n", &[]);
        set(0o000);
        let state = w.state().await;
        let mut said = Vec::new();
        for op in ["skills.update", "skills.remove", "skills.reveal"] {
            let f = w.asks(op, key.clone()).await.unwrap_err();
            let place = "may not look into “harbor/.claude/skills/tides”";
            assert!(f.message.contains(place), "{}", f.message);
            said.push(f.code);
        }
        let taken = w.puts("s-1", "tides", "claude", "project").await;
        set(0o755);
        assert_eq!(state, "unreadable", "{shut}");
        assert_eq!(said, ["permission"; 3], "{shut}");
        let f = taken.unwrap_err();
        assert_eq!(f.code, "bad");
        // Connect's own dialog says all of the path.
        let place = w.project.join(".claude/skills/tides");
        let place = format!("may not look into “{}”", place.display());
        assert!(f.message.contains(&place), "{}", f.message);
        assert_eq!(w.state().await, "ok", "{shut}");
        assert_eq!(w.installed().await.len(), 1);
    }
}

/// A skill that isn't there for the account any more has no update.
#[tokio::test]
async fn an_update_that_is_gone_is_none() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    for hidden in [false, true] {
        w.has("s-1", "tides", "New.\n", &[GUIDE, RUN]);
        assert_eq!(check(&w).await, "update");
        let was = lock(&w.kept).skills.remove("s-1").unwrap();
        lock(&w.kept).hidden = hidden;
        assert_eq!(check(&w).await, "unknown", "{hidden}");
        // When the server is only unwell, what is known stays.
        lock(&w.kept).hidden = false;
        lock(&w.kept).skills.insert("s-1".into(), was);
        assert_eq!(check(&w).await, "update");
        w.down.store(true, Ordering::SeqCst);
        assert_eq!(check(&w).await, "update");
        w.down.store(false, Ordering::SeqCst);
    }
}
