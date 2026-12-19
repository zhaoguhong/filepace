use super::*;
use std::{collections::HashSet, path::Path};

#[derive(Default)]
pub(super) struct Codex {
    thread: Option<String>,
    streamed: HashSet<String>,
    turn: Option<String>,
    ready: bool,
    version: String,
    model: String,
    effort: String,
}

impl Codex {
    pub(super) fn configured(provider: &Provider) -> Self {
        Self {
            model: provider.model.clone(),
            effort: provider.effort.clone(),
            ..Self::default()
        }
    }

    pub(super) fn start(&self) -> Value {
        json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"filepace","title":"Filepace","version":env!("CARGO_PKG_VERSION")}}})
    }

    pub(super) fn receive(
        &mut self,
        event: &Value,
        cwd: &Path,
        prompt: Option<&str>,
    ) -> Result<Step, String> {
        if event.get("id").is_some() && event.get("method").is_some() {
            return Ok(Step::reply(
                json!({"id":event["id"],"error":{"code":-32601,"message":"Filepace does not grant tool requests"}}),
            ));
        }
        if prompt.is_none() && self.thread.is_some() && event["id"] == 4 {
            // Older versions may not implement model/list. A verified blank
            // read-only thread is still a successful handshake in that case.
            let mut status = connection_status("只读会话已建立", &self.version);
            if let Some(models) = event["result"]["data"].as_array() {
                status.models = model_ids(
                    models
                        .iter()
                        .filter(|m| m["hidden"] != true)
                        .filter_map(|m| m["model"].as_str().or_else(|| m["id"].as_str())),
                );
            }
            return Ok(status);
        }
        if event.get("error").is_some_and(|e| !e.is_null()) {
            return Err("Codex 拒绝了请求，请检查本机的登录状态和 app-server 版本".into());
        }
        if event["id"] == 1 && !self.ready {
            self.ready = true;
            self.version = event["result"]["userAgent"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let mut start = json!({"method":"thread/start","id":2,
                "params":{"cwd":cwd,"sandbox":"read-only","ephemeral":true,"approvalPolicy":"never",
                "config":{"web_search":"disabled"},"developerInstructions":"Answer only from the supplied message. Do not call tools or access the filesystem."}});
            if !self.model.is_empty() {
                start["params"]["model"] = json!(self.model);
            }
            return Ok(Step::reply(start));
        }
        if event["id"] == 2 && self.ready && self.thread.is_none() {
            let result = &event["result"];
            if result["sandbox"]["type"] != "readOnly"
                || result["sandbox"]["networkAccess"] != false
            {
                return Err("Codex 未进入只读模式，已停止发送".into());
            }
            let id = result["thread"]["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("无法创建 Codex 对话")?;
            self.thread = Some(id.to_owned());
            let Some(prompt) = prompt else {
                return Ok(Step::reply(
                    json!({"method":"model/list","id":4,"params":{"limit":32,"includeHidden":false}}),
                ));
            };
            let mut turn = json!({"method":"turn/start","id":3,"params":{"threadId":id,"input":[{"type":"text","text":prompt,"text_elements":[]}]}});
            if !self.effort.is_empty() {
                turn["params"]["effort"] = json!(self.effort);
            }
            return Ok(Step::reply(turn));
        }
        // During a probe, never render unsolicited text or a stray turn.
        if prompt.is_none() {
            return Ok(Step::default());
        }
        if event["id"] == 3 && self.thread.is_some() {
            self.turn = Some(
                event["result"]["turn"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("Codex 未能开始本轮对话")?
                    .to_owned(),
            );
            return Ok(Step::default());
        }
        let params = &event["params"];
        if let (Some(turn), Some(id)) = (
            &self.turn,
            params["turnId"]
                .as_str()
                .or_else(|| params["turn"]["id"].as_str()),
        ) && turn != id
        {
            return Ok(Step::default());
        }
        if self.thread.is_none() || params["threadId"].as_str() != self.thread.as_deref() {
            return Ok(Step::default());
        }
        let mut step = Step::default();
        match event["method"].as_str() {
            Some("item/agentMessage/delta") => {
                if let Some(id) = params["itemId"].as_str() {
                    self.streamed.insert(id.to_owned());
                    step.text = params["delta"].as_str().unwrap_or_default().to_owned();
                }
            }
            Some("item/completed") if params["item"]["type"] == "agentMessage" => {
                let item = &params["item"];
                if !self
                    .streamed
                    .contains(item["id"].as_str().unwrap_or_default())
                {
                    step.text = item["text"].as_str().unwrap_or_default().to_owned();
                }
            }
            Some("error") if params["willRetry"] != true => {
                return Err("Codex 请求失败，请检查登录、网络和可用额度".into());
            }
            Some("turn/completed") => {
                if params["turn"]["status"] != "completed" {
                    return Err("Codex 没有完成回答，请检查登录或稍后重试".into());
                }
                step.done = true;
            }
            _ => {}
        }
        Ok(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_thread_requires_read_only_and_routes_only_its_own_messages() {
        let tmp = tempfile::tempdir().unwrap();
        let mut model = Codex::default();
        let mut send = |v: Value| model.receive(&v, tmp.path(), Some("question"));
        let init = send(json!({"id":1,"result":{}})).unwrap().reply.unwrap();
        assert_eq!(init["params"]["sandbox"], "read-only");
        assert_eq!(init["params"]["ephemeral"], true);
        assert_eq!(init["params"]["cwd"], json!(tmp.path()));
        assert!(send(json!({"id":2,"result":{"sandbox":{"type":"workspaceWrite"}}})).is_err());
        assert!(
            send(json!({"id":2,"result":{"sandbox":{"type":"readOnly","networkAccess":true}}}))
                .is_err()
        );
        let question =
            send(json!({"id":2,"result":{"thread":{"id":"abc"},"sandbox":{"type":"readOnly","networkAccess":false}}}))
                .unwrap()
                .reply
                .unwrap();
        assert_eq!(question["params"]["input"][0]["text"], "question");
        send(json!({"id":3,"result":{"turn":{"id":"active"}}})).unwrap();
        assert!(send(json!({"method":"item/agentMessage/delta","params":{"threadId":"abc","turnId":"other","itemId":"other","delta":"x"}})).unwrap().text.is_empty());
        let mut delta = json!({"method":"item/agentMessage/delta","params":{"threadId":"other","itemId":"42","delta":"部分"}});
        assert!(send(delta.clone()).unwrap().text.is_empty());
        delta["params"]["threadId"] = "abc".into();
        assert_eq!(send(delta).unwrap().text, "部分");
        let req = send(json!({"method":"item/fileChange/requestApproval","id":52})).unwrap();
        assert!(req.reply.unwrap().get("error").is_some());
        assert!(send(json!({"method":"turn/completed","params":{"threadId":"abc","turn":{"status":"completed"}}})).unwrap().done);
    }
    #[test]
    fn probe_stops_at_read_only_thread_and_live_requests_use_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        for prompt in [None, Some("synthetic")] {
            let mut client = Codex {
                model: "example".into(),
                effort: "high".into(),
                ..Codex::default()
            };
            let thread = client
                .receive(
                    &json!({"id":1,"result":{"userAgent":"codex/1.2.3 private"}}),
                    tmp.path(),
                    prompt,
                )
                .unwrap()
                .reply
                .unwrap();
            assert_eq!(thread["params"]["model"], "example");
            let step = client
                .receive(
                    &json!({"id":2,"result":{"thread":{"id":"abc"},
                "sandbox":{"type":"readOnly","networkAccess":false}}}),
                    tmp.path(),
                    prompt,
                )
                .unwrap();
            if prompt.is_some() {
                let turn = step.reply.unwrap();
                assert_eq!(turn["method"], "turn/start");
                assert_eq!(turn["params"]["effort"], "high");
            } else {
                assert_eq!(step.reply.unwrap()["method"], "model/list");
                let step = client
                    .receive(
                        &json!({"id":4,"result":{"data":[
                            {"id":"listed","model":"example"}, {"id":"invalid example"},
                            {"id":"ignored","hidden":true}, {"id":"example"}
                        ]}}),
                        tmp.path(),
                        prompt,
                    )
                    .unwrap();
                assert_eq!(step.models, ["example"]);
                assert!(step.done && step.reply.is_none());
                assert_eq!(step.text, "只读会话已建立 · 版本 1.2.3");
            }
        }
    }
}
