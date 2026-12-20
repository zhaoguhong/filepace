//! Capture the serialized ACP frame delivered to a disposable local process.
use super::*;
use overview::Scope;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};

fn fixture(root: &Path) -> Provider {
    let executable = root.join("offline");
    fs::write(
        &executable,
        r#"#!/bin/sh
set -eu
read -r init
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r new
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"test"}}'
IFS= read -r msg
printf '%s\n' "$msg" >> "$0.log"
pwd -P >> "$0.dirs"
if test -e "$0.pause"; then
    echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}}'
    read -r wait
else
    echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"complete"}}}}'
    echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    Provider::custom("offline", executable.to_str().unwrap(), "").unwrap()
}

fn loaded(b: &mut Browser) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while b.tab(b.active_pane).loading {
        b.poll();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ask(
    provider: &Provider,
    b: &Browser,
    turns: &mut Vec<Turn>,
    scope: HistoryScope,
    question: &str,
    attachment: Attachment,
    pause: bool,
) {
    assert!(attachment.matches(b));
    let side = b.active_pane;
    let directory = b.tab(side).path.clone();
    let prior = Prior::collect(turns, scope, &directory, side);
    let mut turn = Turn {
        question: question.into(),
        context: Some(attachment),
        side,
        directory,
        ..Default::default()
    };
    let running = turn.send(provider.clone(), prior.iter().map(Prior::request).collect());
    loop {
        match running.events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Models(_) => continue,
            Event::Delta(text) => {
                turn.answer += &text;
                if pause {
                    assert_eq!(turn.answer, "partial");
                    turn.error = Some("已停止生成".into());
                    break;
                }
            }
            Event::Finished(result) => {
                result.unwrap();
                assert_eq!(turn.answer, "complete");
                break;
            }
        }
    }
    drop(running);
    turns.push(turn);
}

#[test]
fn reviewed_pane_summaries_and_history_match_acp_after_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let provider = fixture(root);
    let left = root.join("secret-A/photos");
    let right = root.join("secret-B/photos");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    let files = [
        left.join("hidden-name.png"),
        right.join("hidden-name.zip"),
        right.join("hidden-name2.zip"),
    ];
    for path in &files {
        fs::write(path, b"private-body").unwrap();
    }

    let mut b = Browser::new(left);
    b.toggle_split();
    b.focus(0);
    loaded(&mut b);
    let mut turns = Vec::new();
    let mut send = |b: &Browser, scope, question: &str, attachment, pause| {
        ask(&provider, b, &mut turns, scope, question, attachment, pause);
    };
    let a = Attachment::overview(&b, Scope::List).unwrap();
    let left_summary = json!(a.summary().collect::<Vec<_>>());
    assert!(left_summary.to_string().contains("图片 1 个"));
    send(&b, HistoryScope::Recent, "左侧概况", a, false);

    b.go(1, right);
    b.focus(1);
    loaded(&mut b);
    let a = Attachment::overview(&b, Scope::List).unwrap();
    let right_summary = json!(a.summary().collect::<Vec<_>>());
    assert!(right_summary.to_string().contains("压缩包 2 个"));
    send(&b, HistoryScope::Recent, "这边呢", a.clone(), false);
    fs::write(root.join("offline.pause"), b"").unwrap();
    send(&b, HistoryScope::Here, "继续", a.clone(), true);
    fs::remove_file(root.join("offline.pause")).unwrap();
    send(&b, HistoryScope::Here, "继续", a, false);
    b.select(1, 0, false, false);
    let first = Attachment::overview(&b, Scope::Selection).unwrap();
    b.select(1, 1, false, false);
    assert!(!first.matches(&b));
    let fresh = Attachment::overview(&b, Scope::Selection).unwrap();
    let selected_summary = json!(fresh.summary().collect::<Vec<_>>());
    send(&b, HistoryScope::Off, "只看选区", fresh, false);

    let log = fs::read_to_string(root.join("offline.log")).unwrap();
    for private in [
        "secret-",
        "photos",
        "hidden-name",
        "private-body",
        "partial",
        root.to_str().unwrap(),
    ] {
        assert!(!log.contains(private));
    }
    let frames = log
        .lines()
        .map(|line| {
            let rpc: Value = serde_json::from_str(line).unwrap();
            assert_eq!(rpc["method"], "session/prompt");
            let prompt = rpc["params"]["prompt"][0]["text"].as_str().unwrap();
            serde_json::from_str::<Value>(prompt.lines().last().unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 5);
    for (frame, turn) in frames.iter().zip(&turns) {
        assert_eq!(frame["request"], turn.request());
        assert_eq!(frame["request"]["attachment"], json!([]));
    }
    assert_eq!(frames[0]["request"]["summary"], left_summary);
    assert_eq!(frames[0]["priorTurns"], json!([]));
    assert_eq!(frames[1]["request"]["summary"], right_summary);
    assert_eq!(
        frames[1]["priorTurns"],
        json!([{"location":"其他目录 1 · 另一栏","user":frames[0]["request"],"answer":"complete"}])
    );
    assert_eq!(
        frames[2]["priorTurns"],
        json!([{"location":"本轮目录","user":frames[1]["request"],"answer":"complete"}])
    );
    assert_eq!(frames[2], frames[3]);
    assert_eq!(frames[4]["request"]["summary"], selected_summary);
    assert_eq!(frames[4]["priorTurns"], json!([]));
    for path in files {
        assert_eq!(fs::read(path).unwrap(), b"private-body");
    }

    let dirs = fs::read_to_string(root.join("offline.dirs")).unwrap();
    let dirs = dirs
        .lines()
        .map(Path::new)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(dirs.len(), 5);
    let deadline = Instant::now() + Duration::from_secs(5);
    while dirs.iter().any(|p| p.exists()) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}
