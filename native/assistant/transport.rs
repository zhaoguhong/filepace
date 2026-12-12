use super::*;
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

const LINE_LIMIT: u64 = 1024 * 1024;
const ANSWER_LIMIT: usize = 128 * 1024;

mod process;

pub(super) fn cancel(stop: &Cancel) {
    process::cancel(stop);
}

fn next_line(reader: &mut impl BufRead) -> Result<Option<Value>, String> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader
            .by_ref()
            .take(LINE_LIMIT + 1)
            .read_until(b'\n', &mut buf)
            .map_err(|_| "读取 AI 输出失败")?
            == 0
        {
            return Ok(None);
        }
        if buf.len() as u64 > LINE_LIMIT {
            return Err("AI 返回的数据过大".into());
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        return serde_json::from_slice(&buf)
            .map(Some)
            .map_err(|_| "AI 工具返回了不支持的数据，请升级客户端".into());
    }
}

fn command_for(provider: &Provider, cwd: &Path) -> Command {
    let mut command = Command::new(&provider.executable);
    if let Ok(path) = env::join_paths(locations()) {
        command.env("PATH", path);
    }
    command
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

// Claude has no handshake in --print mode. Use only its documented status
// and version queries. Never display or persist raw auth JSON.
fn claude_status(provider: &Provider, cwd: &Path, stop: &Cancel) -> Result<String, String> {
    let read = |args: &[&str]| -> Result<Vec<u8>, String> {
        let mut command = command_for(provider, cwd);
        command.args(args).stdin(Stdio::null());
        let mut proc = process::Process::spawn(&mut command, stop)
            .map_err(|_| "无法启动 Claude Code，请检查路径")?;
        let output = proc
            .child
            .stdout
            .take()
            .ok_or("无法读取 Claude Code 状态")?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut data = Vec::new();
            if output.take(65537).read_to_end(&mut data).is_ok() && data.len() <= 65536 {
                let _ = tx.send(data);
            }
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if stop.load(Ordering::Acquire) {
                return Err("已停止".into());
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => return Ok(data),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("无法读取 Claude Code 状态".into());
                }
            }
        }
        Err("检测 Claude Code 超时，请在终端检查登录状态".into())
    };
    let info: Value = serde_json::from_slice(&read(&["auth", "status"])?)
        .map_err(|_| "无法识别 Claude Code 登录状态，请更新客户端")?;
    match info["loggedIn"].as_bool() {
        Some(true) => {}
        Some(false) => return Err("请先登录 Claude Code，然后重新检测".into()),
        None => return Err("无法识别 Claude Code 登录状态，请更新客户端".into()),
    }
    let version = read(&["--version"])?;
    Ok(connection_status("已登录", &String::from_utf8_lossy(&version)).text)
}

pub(super) fn run(
    provider: &Provider,
    prompt: Option<&str>,
    stop: &Cancel,
    mut emit: impl FnMut(Event) -> bool,
) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        return Err("已停止".into());
    }
    provider.validate()?;
    let dir = tempfile::Builder::new()
        .prefix("filepace-chat-")
        .tempdir()
        .map_err(|_| "无法创建临时工作目录")?;
    let cwd = dir.path();
    if provider.driver == Driver::Claude && prompt.is_none() {
        let status = claude_status(provider, cwd, stop)?;
        return if emit(Event::Delta(status)) {
            Ok(())
        } else {
            Err("已停止".into())
        };
    }
    let mut command = command_for(provider, cwd);
    command.args(provider.args);
    if provider.driver == Driver::Claude {
        if !provider.model.is_empty() {
            command.args(["--model", &provider.model]);
        }
        if !provider.effort.is_empty() {
            command.args(["--effort", &provider.effort]);
        }
    }
    let mut proc = process::Process::spawn(&mut command, stop)
        .map_err(|e| format!("无法启动 {}。{e}", provider.label))?;
    if stop.load(Ordering::Acquire) {
        return Err("已停止".into());
    }
    let mut input = proc.child.stdin.take().ok_or("无法打开 AI 输入")?;
    let output = proc.child.stdout.take().ok_or("无法打开 AI 输出")?;
    let (messages, out) = mpsc::sync_channel(32);
    let (send, requests) = mpsc::sync_channel::<String>(16);
    let once = provider.driver == Driver::Claude;
    thread::spawn(move || {
        for data in requests {
            if writeln!(input, "{data}")
                .and_then(|_| input.flush())
                .is_err()
                || once
            {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut reader = BufReader::new(output);
        loop {
            match next_line(&mut reader) {
                Ok(None) => break,
                Ok(Some(event)) => {
                    if messages.send(Ok(event)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = messages.send(Err(e));
                    break;
                }
            }
        }
    });
    let mut acp = acp::Acp::configured(provider);
    let mut codex = codex::Codex::configured(provider);
    let mut claude = Claude::default();
    let write = |line: String| {
        send.try_send(line)
            .map_err(|_| "AI 工具无法接收请求".to_owned())
    };
    write(match provider.driver {
        Driver::Claude => prompt.ok_or("请填写问题")?.to_owned(),
        Driver::Codex => codex.start().to_string(),
        Driver::Acp => acp.start().to_string(),
    })?;
    let start = Instant::now();
    let timeout = Duration::from_secs(if prompt.is_some() { 180 } else { 20 });
    let mut bytes = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("已停止".into());
        }
        if start.elapsed() > timeout {
            if prompt.is_none() {
                return Err("检测助手超时，请检查登录和版本".into());
            }
            return Err("助手等待超时，请检查网络或缩短问题".into());
        }
        let event = match out.recv_timeout(Duration::from_millis(100)) {
            Ok(value) => value?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(format!(
                    "{} 已退出。请确认已在终端登录，且已更新至支持对话的版本。",
                    provider.label
                ));
            }
        };
        let step = match provider.driver {
            Driver::Acp => acp.receive(&event, cwd, prompt)?,
            Driver::Claude => claude.receive(&event)?,
            Driver::Codex => {
                let step = codex.receive(&event, cwd, prompt)?;
                if event["id"] == 1 && event.get("result").is_some() {
                    write(json!({"method":"initialized"}).to_string())?;
                }
                step
            }
        };
        if let Some(value) = step.reply {
            write(value.to_string())?;
        }
        if prompt.is_none() && !step.models.is_empty() && !emit(Event::Models(step.models)) {
            return Err("已停止".into());
        }
        if !step.text.is_empty() {
            bytes += step.text.len();
            if bytes > ANSWER_LIMIT {
                return Err("回复超过 128 KiB，已停止生成".into());
            }
            if !emit(Event::Delta(step.text)) {
                return Err("已停止".into());
            }
        }
        if step.done {
            return if bytes == 0 {
                Err("助手没有返回文本".into())
            } else {
                Ok(())
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_individual_frames_and_rejects_oversized_events() {
        let mut data = &b"\n{\"a\":1}\n{\"a\":2}\n"[..];
        assert_eq!(next_line(&mut data).unwrap().unwrap()["a"], 1);
        assert_eq!(next_line(&mut data).unwrap().unwrap()["a"], 2);
        assert_eq!(next_line(&mut data).unwrap(), None);
        assert!(next_line(&mut &vec![b'x'; LINE_LIMIT as usize + 1][..]).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn claude_probe_only_requests_auth_and_version_while_chat_uses_validated_flags() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let executable = tmp.path().join("claude fixture");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
case "$*" in
    "auth status") echo '{"loggedIn":true,"email":"private","configDirectory":"/private"}' ;;
    "--version") echo '2.1.22 (Claude Code)' ;;
    "--model sonnet --effort medium")
        read -r prompt
        test "$prompt" = synthetic || exit 1
        echo '{"type":"result","result":"OK"}'
        ;;
    *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let provider = Provider {
            id: "claude",
            method: "claude",
            label: "fixture",
            model: "sonnet".into(),
            effort: "medium".into(),
            executable,
            driver: Driver::Claude,
            args: &[],
        };
        for (prompt, expected) in [(None, "已登录 · 版本 2.1.22"), (Some("synthetic"), "OK")]
        {
            let mut text = String::new();
            run(&provider, prompt, &Cancel::default(), |event| {
                let Event::Delta(chunk) = event else {
                    panic!("unexpected models")
                };
                text.push_str(&chunk);
                true
            })
            .unwrap();
            assert_eq!(text, expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn exercises_piped_process_and_cancellation_without_provider_accounts() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let executable = tmp.path().join("fixture");
        std::fs::write(&executable,r#"#!/bin/sh
read -r first
printf '%s\n' '{"id":1,"result":{}}'
read -r ack
read -r thread
printf '%s\n' '{"id":2,"result":{"thread":{"id":"local"},"sandbox":{"type":"readOnly","networkAccess":false}}}'
read -r question
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"local","itemId":"1","delta":"hello"}}'
printf '%s\n' '{"method":"turn/completed","params":{"threadId":"local","turn":{"status":"completed"}}}'
"#).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let provider = Provider {
            id: "fixture",
            method: "fixture",
            model: String::new(),
            effort: String::new(),
            label: "fixture",
            executable,
            driver: Driver::Codex,
            args: &[],
        };
        let stop = Cancel::default();
        let mut result = String::new();
        run(&provider, Some("synthetic"), &stop, |text| {
            let Event::Delta(text) = text else {
                panic!("unexpected model data during a live turn")
            };
            result += &text;
            true
        })
        .unwrap();
        assert_eq!(result, "hello");
        assert!(
            run(&provider, Some("synthetic"), &stop, |_| {
                stop.store(true, Ordering::Relaxed);
                true
            })
            .is_err()
        );
    }
    #[cfg(unix)]
    #[test]
    fn acp_transport_returns_model_suggestions_only_during_explicit_probes() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let executable = tmp.path().join("qwen fixture");
        std::fs::write(&executable,r#"#!/bin/sh
test "$*" = --acp || exit 1
read -r init
case "$init" in *initialize*) ;; *) exit 1;; esac
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"fixture","version":"4.2.1"}}}'
read -r new
case "$new" in *session/new*) ;; *) exit 1;; esac
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"x","configOptions":[{"id":"example","type":"select","category":"model","currentValue":"local","options":[{"group":"one","options":[{"value":"local"},{"value":"sk-private"},{"value":"--flag"}]}]}]}}'
read -r message
case "$message" in *session/prompt*synthetic*) ;; *) exit 1;; esac
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"x","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"OK"}}}}'
echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
"#).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let provider = Provider {
            id: "qwen",
            method: "qwen",
            label: "fixture",
            model: String::new(),
            effort: String::new(),
            executable,
            driver: Driver::Acp,
            args: &["--acp"],
        };
        for prompt in [None, Some("synthetic")] {
            let mut models = Vec::new();
            let mut text = String::new();
            run(&provider, prompt, &Cancel::default(), |event| {
                match event {
                    Event::Delta(chunk) => text.push_str(&chunk),
                    Event::Models(items) => models.extend(items),
                    _ => panic!("unexpected transport event"),
                }
                true
            })
            .unwrap();
            if prompt.is_none() {
                assert_eq!(models, ["local"]);
                assert_eq!(text, "ACP v1 会话已建立 · 版本 4.2.1");
            } else {
                assert!(models.is_empty());
                assert_eq!(text, "OK");
            }
        }
    }
}
