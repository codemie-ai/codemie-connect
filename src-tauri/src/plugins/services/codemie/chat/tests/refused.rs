//! A message that is refused by something else than CodeMie's own sign-in.
use super::*;

fn text() -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "text": "x"})
}

#[tokio::test]
async fn a_message_that_is_refused_does_not_end_the_session() {
    let page = "<!DOCTYPE html><title>Blocked</title>";
    let refusals = [
        // What the assistant uses wants another sign-in, and the server says no more than that.
        Answer::refused(
            401,
            json!({"error": {"message": "The tool server said no", "details": MARK}}),
        ),
        // A filter in front of the server doesn't like the words.
        Answer::raw(403, page).with("content-type", "text/html"),
        Answer::raw(200, page).with("content-type", "text/html"),
    ];
    for refusal in refusals {
        let w = World::new().await;
        let c = &w.env.services.codemie;
        // Most servers give both, and a message isn't sent once more with the other one.
        let user = json!({"user_id": "u-mira", "name": "Mira Holt"});
        let cookies = [("_oauth2_proxy", "mira")];
        let both = Account::sample(&w.server.origin, &cookies, Some("mira"), &user);
        c.save(both).unwrap();
        w.next((refusal, json!({"message": "", "status": "error"})));
        let e = call(&w.env, "chat.send", text()).await.unwrap_err();
        assert_eq!(e.code, "permission", "{}", e.message);
        for part in ["still signed in", "its own sign-in", "filter"] {
            assert!(e.message.contains(part), "{}", e.message);
        }
        assert!(!c.held().expired);
        assert_eq!(w.messages().len(), 1);
        // It is nothing that lasts: the next one goes.
        w.next(saying("ok"));
        let s = w.send(text()).await;
        assert_eq!(w.over(&s).await["state"], "done");
    }
}

#[tokio::test]
async fn a_message_ends_a_session_that_has_ended() {
    let w = World::new().await;
    let c = &w.env.services.codemie;
    c.save(account(&w.server, "nobody")).unwrap();
    assert_eq!(refused(&w.env, "chat.send", text()).await, "expired");
    assert!(c.held().expired);
    assert_eq!(w.messages().len(), 0);
}
