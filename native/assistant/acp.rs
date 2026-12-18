//! One ACP v1 turn, over JSON-RPC 2.0. The transport owns framing, timeouts
//! and process isolation. This client exposes neither files nor terminals.
use super::{ModelOptions, Provider, Step, catalog::validate_model, connection_status};
use serde_json::{Value, json};
use std::path::Path;

enum Phase {
    Initialize,
    GoogleLogin,
    NewSession,
    Model,
    LegacyModel,
    Effort,
    Prompt,
    Closed,
}

pub(super) struct Acp {
    phase: Phase,
    expected: u64,
    session: String,
    model: String,
    effort: String,
    version: String,
    require_plan: bool,
    google_login: bool,
    antigravity: bool,
    pub(super) options: Option<ModelOptions>,
}

impl Acp {
    pub(super) fn configured(provider: &Provider) -> Self {
        Self {
            model: provider.model.clone(),
            effort: provider.effort.clone(),
            require_plan: provider.method == "zcode",
            antigravity: provider.method == "antigravity",
            ..Self::new()
        }
    }

    fn new() -> Self {
        Self {
            phase: Phase::Initialize,
            expected: 1,
            session: String::new(),
            model: String::new(),
            effort: String::new(),
            version: String::new(),
            require_plan: false,
            google_login: false,
            antigravity: false,
            options: None,
        }
    }

    pub(super) fn request_google_login(&mut self) {
        self.google_login = self.antigravity;
    }

    pub(super) fn start(&self) -> Value {
        json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize",
            "params":{
                "protocolVersion":1, "clientCapabilities":{},
                "clientInfo":{"name":"filepace","title":"Filepace","version":env!("CARGO_PKG_VERSION")}
            }
        })
    }

    pub(super) fn receive(
        &mut self,
        event: &Value,
        cwd: &Path,
        prompt: Option<&str>,
    ) -> Result<Step, String> {
        if matches!(self.phase, Phase::Closed) {
            return Err("ACP 对话已经结束".into());
        }
        if event["jsonrpc"] != "2.0" {
            return Err("ACP 消息缺少 JSON-RPC 2.0 标识".into());
        }
        if let Some(method) = event.get("method") {
            let method = method.as_str().ok_or("ACP 方法名称无效")?;
            if event.get("result").is_some() || event.get("error").is_some() {
                return Err("ACP 请求与响应字段冲突".into());
            }
            if let Some(id) = event.get("id") {
                if !id.is_string() && !id.is_i64() && !id.is_u64() {
                    return Err("ACP 请求编号无效".into());
                }
                // Agent-initiated requests have their own ID space. They
                // cannot advance the pending initialize/new/prompt exchange.
                if method == "session/request_permission" {
                    let outcome = self.deny(&event["params"]);
                    return Ok(Step::reply(
                        json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}}),
                    ));
                }
                return Ok(Step::reply(json!({
                    "jsonrpc":"2.0","id":id,
                    "error":{"code":-32601,"message":"Method not supported"}
                })));
            }
            return self.notification(method, &event["params"]);
        }

        if event["id"].as_u64() != Some(self.expected) {
            return Err("ACP 响应编号与当前请求不符".into());
        }
        if let Some(error) = event.get("error") {
            if event.get("result").is_some() || !error["message"].is_string() {
                return Err("ACP 错误响应格式无效".into());
            }
            let code = error["code"].as_i64().ok_or("ACP 错误编号无效")?;
            // Agents may include credentials, environment or command output
            // in the error payload. Only the numeric code reaches the UI.
            return Err(match code {
                -32000 if self.antigravity => {
                    "请先登录 Antigravity，在「设置 → AI 助手」选择「使用 Google 登录」。".into()
                }
                -32000 => "请先登录对应的 ACP 客户端，然后重新检测".into(),
                -32601 => "ACP 助手不支持所需的协议方法".into(),
                _ => format!("ACP 助手请求失败（错误码 {code}）"),
            });
        }
        let result = event.get("result").ok_or("ACP 响应缺少结果")?;
        if self.require_plan
            && matches!(
                self.phase,
                Phase::NewSession | Phase::Model | Phase::LegacyModel | Phase::Effort
            )
        {
            let mut modes = result["configOptions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|o| o["category"] == "mode" || o["id"] == "mode")
                .map(|o| &o["currentValue"])
                .chain(result.get("modes").map(|m| &m["currentModeId"]))
                .peekable();
            if (matches!(self.phase, Phase::NewSession) && modes.peek().is_none())
                || modes.any(|mode| mode != "plan")
            {
                return Err("请将 ZCode ACP 的会话模式设为 plan，确认后再连接。".into());
            }
        }
        match self.phase {
            Phase::Initialize => {
                if result["protocolVersion"].as_u64() != Some(1) {
                    return Err("助手未协商 ACP v1 协议".into());
                }
                if !cwd.is_absolute() {
                    return Err("ACP 会话需要绝对工作目录".into());
                }
                self.version = result["agentInfo"]["version"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                if self.google_login {
                    if !result["authMethods"]
                        .as_array()
                        .is_some_and(|methods| methods.iter().any(|m| m["id"] == "oauth-personal"))
                    {
                        return Err("当前 agy 未提供浏览器登录，请更新 Antigravity CLI。".into());
                    }
                    self.expected += 1;
                    self.phase = Phase::GoogleLogin;
                    return Ok(Step::reply(json!({
                        "jsonrpc":"2.0","id":self.expected,"method":"authenticate",
                        "params":{"methodId":"oauth-personal"}
                    })));
                }
                self.new_session(cwd)
            }
            Phase::GoogleLogin => self.new_session(cwd),
            Phase::NewSession => {
                let id = result["sessionId"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("ACP 助手未返回有效会话编号")?;
                self.expected += 1;
                self.session = id.to_owned();
                if prompt.is_none() {
                    self.options = Some(offered_options(result));
                }
                if !self.model.is_empty() {
                    if let Some(option) = selection(result, Setting::Model) {
                        if let Some(step) = self.change(option, Setting::Model)? {
                            self.phase = Phase::Model;
                            return Ok(step);
                        }
                    } else {
                        // Some v1 agents expose only the older model list.
                        let models = &result["models"];
                        if models["currentModelId"] != self.model {
                            if !models["availableModels"].as_array().is_some_and(|list| {
                                list.iter().any(|item| item["modelId"] == self.model)
                            }) {
                                return Err(Setting::Model.unavailable());
                            }
                            self.phase = Phase::LegacyModel;
                            return Ok(Step::reply(json!({
                                "jsonrpc":"2.0","id":self.expected,"method":"session/set_model",
                                "params":{"sessionId":id,"modelId":self.model}
                            })));
                        }
                    }
                }
                self.configure_effort(result, prompt)
            }
            Phase::Model => {
                self.expected += 1;
                if prompt.is_none() {
                    self.options = Some(offered_options(result));
                }
                if !selection(result, Setting::Model)
                    .is_some_and(|o| o["currentValue"] == self.model)
                {
                    return Err(Setting::Model.unavailable());
                }
                self.configure_effort(result, prompt)
            }
            Phase::LegacyModel => {
                self.expected += 1;
                if prompt.is_none() {
                    let mut options = offered_options(result);
                    if options.ids.is_empty()
                        && let Some(old) = self.options.take()
                    {
                        options.ids = old.ids;
                        options.labels = old.labels;
                    }
                    if options.current.is_empty() {
                        options.current.clone_from(&self.model);
                    } else if options.current != self.model {
                        return Err(Setting::Model.unavailable());
                    }
                    self.options = Some(options);
                }
                // A legacy set_model response need not report fresh options.
                // Never guess an effort setting after changing the model.
                self.configure_effort(result, prompt)
            }
            Phase::Effort => {
                self.expected += 1;
                if prompt.is_none() {
                    self.options = Some(offered_options(result));
                }
                if !selection(result, Setting::Effort)
                    .is_some_and(|o| o["currentValue"] == self.effort)
                {
                    return Err(Setting::Effort.unavailable());
                }
                if !self.model.is_empty()
                    && selection(result, Setting::Model)
                        .is_some_and(|o| o["currentValue"] != self.model)
                {
                    return Err(Setting::Model.unavailable());
                }
                self.begin(prompt)
            }
            Phase::Prompt => {
                self.phase = Phase::Closed;
                match result["stopReason"].as_str() {
                    Some("end_turn") => Ok(Step {
                        done: true,
                        ..Step::default()
                    }),
                    Some("cancelled") => Err("ACP 助手已取消本轮对话".into()),
                    Some("refusal") => Err("ACP 助手拒绝回答本次请求".into()),
                    Some("max_tokens" | "max_turn_requests") => {
                        Err("ACP 助手达到本轮上限，回答可能不完整".into())
                    }
                    _ => Err("ACP 对话缺少有效的结束原因".into()),
                }
            }
            Phase::Closed => unreachable!(),
        }
    }

    fn new_session(&mut self, cwd: &Path) -> Result<Step, String> {
        let cwd = cwd.to_str().ok_or("ACP 工作目录无法转换为 UTF-8")?;
        self.expected += 1;
        self.phase = Phase::NewSession;
        Ok(Step::reply(json!({
            "jsonrpc":"2.0","id":self.expected,"method":"session/new",
            "params":{"cwd":cwd,"mcpServers":[]}
        })))
    }

    // Only set model and effort values advertised by this agent.
    fn change(&self, option: &Value, setting: Setting) -> Result<Option<Step>, String> {
        let value = match setting {
            Setting::Model => &self.model,
            Setting::Effort => &self.effort,
        };
        if option["currentValue"] == *value {
            return Ok(None);
        }
        let allowed = option["options"].as_array().is_some_and(|options| {
            options.iter().any(|choice| {
                choice["value"] == *value
                    || choice["options"]
                        .as_array()
                        .is_some_and(|group| group.iter().any(|v| v["value"] == *value))
            })
        });
        if !allowed {
            return Err(setting.unavailable());
        }
        Ok(Some(Step::reply(json!({
            "jsonrpc":"2.0","id":self.expected,"method":"session/set_config_option",
            "params":{"sessionId":self.session,"configId":option["id"],"value":value}
        }))))
    }

    fn configure_effort(&mut self, result: &Value, prompt: Option<&str>) -> Result<Step, String> {
        if !self.effort.is_empty() {
            let option =
                selection(result, Setting::Effort).ok_or_else(|| Setting::Effort.unavailable())?;
            if let Some(step) = self.change(option, Setting::Effort)? {
                self.phase = Phase::Effort;
                return Ok(step);
            }
        }
        self.begin(prompt)
    }

    fn begin(&mut self, prompt: Option<&str>) -> Result<Step, String> {
        let Some(prompt) = prompt else {
            self.phase = Phase::Closed;
            return Ok(connection_status("ACP v1 会话已建立", &self.version));
        };
        self.phase = Phase::Prompt;
        Ok(Step::reply(json!({
            "jsonrpc":"2.0","id":self.expected,"method":"session/prompt",
            "params":{"sessionId":self.session,"prompt":[{"type":"text","text":prompt}]}
        })))
    }

    fn notification(&self, method: &str, params: &Value) -> Result<Step, String> {
        // Never render thoughts, tool results, user echoes, or other sessions.
        if method != "session/update" || params["update"]["sessionUpdate"] != "agent_message_chunk"
        {
            return Ok(Step::default());
        }
        let Phase::Prompt = self.phase else {
            return Err("ACP 助手在会话开始前返回了文本".into());
        };
        if params["sessionId"].as_str().ok_or("ACP 消息缺少会话编号")? != self.session {
            return Ok(Step::default());
        }
        let content = &params["update"]["content"];
        if content["type"].as_str().ok_or("ACP 消息缺少内容类型")? != "text" {
            return Ok(Step::default());
        }
        let text = content["text"].as_str().ok_or("ACP 文本片段格式无效")?;
        Ok(Step {
            text: text.to_owned(),
            ..Step::default()
        })
    }

    fn deny(&self, params: &Value) -> Value {
        // Use only a non-persistent rejection explicitly advertised by the
        // agent. A missing or ambiguous option is never treated as permission.
        if let Phase::Prompt = self.phase
            && params["sessionId"].as_str() == Some(self.session.as_str())
            && let Some(options) = params["options"].as_array()
            && let Some(option) = options.iter().find(|o| o["kind"] == "reject_once")
            && let Some(id) = option["optionId"].as_str().filter(|id| !id.is_empty())
            && options.iter().filter(|o| o["optionId"] == id).count() == 1
        {
            return json!({"outcome":"selected","optionId":id});
        }
        json!({"outcome":"cancelled"})
    }
}

#[derive(Clone, Copy)]
enum Setting {
    Model,
    Effort,
}

impl Setting {
    fn unavailable(self) -> String {
        let label = match self {
            Self::Model => "模型",
            Self::Effort => "推理强度",
        };
        format!("此 ACP 会话不支持所选{label}，请更改{label}或恢复默认设置")
    }
}

// DeepSeek Harness uses a JSON pair, ZCode uses provider\model. Keep
// the original string for set_config_option, including its exact escaping.
// These opaque IDs must never reach a CLI argument (notably Claude).
fn model_pair(id: &str) -> Option<[String; 2]> {
    if id.len() > 512 || id.chars().any(char::is_control) {
        return None;
    }
    let pair: [String; 2] = if id.starts_with('[') {
        serde_json::from_str(id).ok()?
    } else {
        let (provider, model) = id.split_once('\\')?;
        [provider.to_owned(), model.to_owned()]
    };
    pair.iter()
        .all(|s| !s.is_empty() && validate_model(s).is_ok())
        .then_some(pair)
}

pub(super) fn valid_model(id: &str) -> bool {
    !id.is_empty() && (validate_model(id).is_ok() || model_pair(id).is_some())
}

pub fn model_label(id: &str) -> String {
    model_pair(id).map_or_else(
        || id.to_owned(),
        |[provider, model]| format!("{provider} · {model}"),
    )
}

pub(super) fn valid_effort(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && validate_model(value).is_ok()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

fn offered_options(result: &Value) -> ModelOptions {
    fn choices(option: &Value) -> impl Iterator<Item = &str> {
        option["options"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|entry| {
                entry["options"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| std::slice::from_ref(entry))
            })
            .filter_map(|v| v["value"].as_str())
    }
    let mut info = ModelOptions::default();
    let mut seen = std::collections::HashSet::new();
    let mut add = |id: &str, label: Option<String>| {
        if info.ids.len() < 128 && valid_model(id) && seen.insert(id.to_owned()) {
            info.ids.push(id.to_owned());
            if let Some(label) = label {
                info.labels.insert(id.to_owned(), label);
            }
        }
    };
    let current = if let Some(opt) = selection(result, Setting::Model) {
        for group in opt["options"].as_array().into_iter().flatten() {
            let items = group["options"].as_array();
            let name = items.and_then(|_| display_name(group));
            for item in items
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(group))
            {
                if let Some(id) = item["value"].as_str() {
                    let label = name
                        .zip(display_name(item))
                        .map(|(group, model)| format!("{group} · {model}"));
                    add(id, label);
                }
            }
        }
        opt["currentValue"].as_str()
    } else {
        let models = &result["models"];
        if let Some(items) = models["availableModels"].as_array() {
            items
                .iter()
                .filter_map(|v| v["modelId"].as_str())
                .for_each(|id| add(id, None));
        }
        models["currentModelId"].as_str()
    };
    if let Some(id) = current.filter(|id| valid_model(id)) {
        info.current = id.to_owned();
    }
    if let Some(opt) = selection(result, Setting::Effort) {
        let mut seen = std::collections::HashSet::new();
        info.efforts = choices(opt)
            .filter(|s| valid_effort(s) && seen.insert(*s))
            .take(16)
            .map(str::to_owned)
            .collect();
        if let Some(id) = opt["currentValue"].as_str().filter(|s| valid_effort(s)) {
            info.current_effort = id.to_owned();
        }
    }
    info
}

fn display_name(item: &Value) -> Option<&str> {
    item["name"].as_str().map(str::trim).filter(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.chars()
                .all(|c| c.is_alphanumeric() || " .-_/:@+()[]".contains(c))
            && !super::catalog::looks_like_key(s)
    })
}

// ACP v1 permits opaque config IDs. A semantic category wins over a
// conventional name, and grouped model choices are allowed.
fn selection(result: &Value, setting: Setting) -> Option<&Value> {
    let options = result["configOptions"].as_array()?;
    options.iter().find(|opt| {
        let Some(id) = opt["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 192)
        else {
            return false;
        };
        if opt["type"] != "select" {
            return false;
        }
        let category = opt["category"].as_str();
        let matches = match setting {
            Setting::Model => category == Some("model") || (category.is_none() && id == "model"),
            Setting::Effort => {
                category == Some("thought_level")
                    || (matches!(category, None | Some("model_config" | "reasoning_effort"))
                        && matches!(
                            id,
                            "thought_level"
                                | "reasoning_effort"
                                | "reasoningEffort"
                                | "effort"
                                | "thinking_level"
                        ))
            }
        };
        matches && options.iter().filter(|o| o["id"] == id).take(2).count() == 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pure protocol fixtures. These paths are never created or accessed.
    fn cwd() -> &'static Path {
        #[cfg(windows)]
        return Path::new(r"C:\acp-fixture");
        #[cfg(not(windows))]
        Path::new("/acp-fixture")
    }

    fn receive(client: &mut Acp, event: Value) -> Result<Step, String> {
        client.receive(&event, cwd(), Some("仅分析给出的统计\n第二行"))
    }

    fn response(id: u32, result: Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"result":result})
    }

    #[test]
    fn google_login_is_explicit_and_separate_from_questions() {
        let init = response(
            1,
            json!({"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}),
        );
        let mut agy = Acp {
            antigravity: true,
            ..Acp::new()
        };
        let new = agy.receive(&init, cwd(), None).unwrap().reply.unwrap();
        assert_eq!(new["method"], "session/new");
        let err = agy
            .receive(
                &json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"secret"}}),
                cwd(),
                None,
            )
            .unwrap_err();
        assert!(err.contains("使用 Google 登录") && !err.contains("secret"));
        let mut login = Acp {
            antigravity: true,
            ..Acp::new()
        };
        login.request_google_login();
        let request = login.receive(&init, cwd(), None).unwrap().reply.unwrap();
        assert_eq!(
            request,
            json!({"jsonrpc":"2.0","id":2,"method":"authenticate","params":{"methodId":"oauth-personal"}})
        );
        let session = login
            .receive(&response(2, json!({})), cwd(), None)
            .unwrap()
            .reply
            .unwrap();
        assert_eq!(session["method"], "session/new");
        assert_eq!(session["id"], 3);
        let done = login.receive(&response(3,json!({"sessionId":"s","models":{"currentModelId":"gemini","availableModels":[{"modelId":"gemini"}]}})),cwd(),None).unwrap();
        assert!(done.done && done.reply.is_none());
        assert_eq!(login.options.unwrap().current, "gemini");
        let mut unsupported = Acp {
            antigravity: true,
            ..Acp::new()
        };
        unsupported.request_google_login();
        assert!(
            unsupported
                .receive(&response(1, json!({"protocolVersion":1})), cwd(), None)
                .is_err()
        );
    }

    fn active() -> Acp {
        let mut acp = Acp::new();
        let start = acp.start();
        assert_eq!(start["id"], 1);
        assert_eq!(start["method"], "initialize");
        assert_eq!(start["params"]["protocolVersion"], 1);
        assert_eq!(start["params"]["clientCapabilities"], json!({}));
        let session = receive(
            &mut acp,
            response(1, json!({"protocolVersion":1,"agentCapabilities":{}})),
        )
        .unwrap()
        .reply
        .unwrap();
        assert_eq!(session["id"], 2);
        assert_eq!(session["method"], "session/new");
        assert_eq!(session["params"], json!({"cwd":cwd(),"mcpServers":[]}));
        let request = receive(&mut acp, response(2, json!({"sessionId":"s"})))
            .unwrap()
            .reply
            .unwrap();
        assert_eq!(request["id"], 3);
        assert_eq!(request["method"], "session/prompt");
        assert_eq!(
            request["params"],
            json!({"sessionId":"s","prompt":[{"type":"text","text":"仅分析给出的统计\n第二行"}]})
        );
        assert_eq!(request.to_string().lines().count(), 1);
        acp
    }

    #[test]
    fn streams_only_the_current_sessions_agent_text_then_closes() {
        let mut client = active();
        let chunk = |session: &str, kind: &str, content: Value| {
            json!({
                "jsonrpc":"2.0", "method":"session/update",
                "params":{"sessionId":session,"update":{"sessionUpdate":kind,"content":content}}
            })
        };
        let text = |s: &str| json!({"type":"text","text":s});
        for event in [
            chunk("other", "agent_message_chunk", text("other")),
            chunk("s", "agent_thought_chunk", text("thought")),
            chunk("s", "user_message_chunk", text("echo")),
            chunk("s", "agent_message_chunk", json!({"type":"image"})),
            chunk("s", "tool_call_update", text("tool")),
        ] {
            let step = receive(&mut client, event).unwrap();
            assert!(step.text.is_empty() && step.reply.is_none() && !step.done);
        }
        for part in ["第一", "段\n", " 下一段"] {
            let step = receive(&mut client, chunk("s", "agent_message_chunk", text(part))).unwrap();
            assert_eq!(step.text, part);
            assert!(!step.done && step.reply.is_none());
        }
        let end = response(3, json!({"stopReason":"end_turn"}));
        assert!(receive(&mut client, end.clone()).unwrap().done);
        assert!(receive(&mut client, end).is_err());
    }

    #[test]
    fn rejects_permissions_and_reverse_rpc_even_when_the_id_matches_our_request() {
        let mut client = active();
        for method in [
            "fs/read_text_file",
            "fs/write_text_file",
            "terminal/create",
            "terminal/output",
            "terminal/kill",
            "terminal/wait_for_exit",
            "terminal/release",
            "_extension",
        ] {
            let request =
                json!({"jsonrpc":"2.0","id":3,"method":method,"params":{"sessionId":"s"}});
            let answer = receive(&mut client, request).unwrap().reply.unwrap();
            assert_eq!(answer["id"], 3);
            assert_eq!(answer["error"]["code"], -32601);
            assert!(answer.get("result").is_none());
        }
        let deny = |options: Value| {
            json!({"jsonrpc":"2.0","method":"session/request_permission","id":"agent",
            "params":{"sessionId":"s","options":options}})
        };
        let allow = json!({"kind":"allow_once","optionId":"yes"});
        let reject = json!({"kind":"reject_once","optionId":"no"});
        let response_value = receive(&mut client, deny(json!([allow, reject])))
            .unwrap()
            .reply
            .unwrap();
        assert_eq!(response_value["id"], "agent");
        assert_eq!(
            response_value["result"]["outcome"],
            json!({"outcome":"selected","optionId":"no"})
        );
        for options in [
            json!([]),
            json!([allow]),
            json!([reject,{"kind":"allow_always","optionId":"no"}]),
        ] {
            let r = receive(&mut client, deny(options)).unwrap().reply.unwrap();
            assert_eq!(r["result"]["outcome"], json!({"outcome":"cancelled"}));
        }
        assert!(
            receive(&mut client, response(3, json!({"stopReason":"end_turn"})))
                .unwrap()
                .done
        );
    }

    #[test]
    fn rejects_unexpected_ids_versions_missing_fields_and_nonfinal_stops() {
        for bad in [
            json!({"id":1,"result":{"protocolVersion":1}}),
            response(2, json!({"protocolVersion":1})),
            response(1, json!({"protocolVersion":2})),
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","result":{}}),
        ] {
            assert!(receive(&mut Acp::new(), bad).is_err());
        }
        let mut client = Acp::new();
        let init = response(1, json!({"protocolVersion":1}));
        assert!(
            client
                .receive(&init, Path::new("relative"), Some("test"))
                .is_err()
        );
        receive(&mut client, init).unwrap();
        assert!(receive(&mut client, response(2, json!({"sessionId":""}))).is_err());
        let error = receive(
            &mut client,
            json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"private"}}),
        )
        .unwrap_err();
        assert!(!error.contains("private"));
        for stop in [
            "max_tokens",
            "max_turn_requests",
            "cancelled",
            "refusal",
            "unknown",
        ] {
            assert!(receive(&mut active(), response(3, json!({"stopReason":stop}))).is_err());
        }
        assert!(receive(&mut active(), response(3, json!({}))).is_err());
    }
    #[test]
    fn applies_advertised_model_then_fresh_effort_options_before_the_prompt() {
        let mut client = Acp::new();
        client.model = "example/new".into();
        client.effort = "high".into();
        receive(&mut client, response(1, json!({"protocolVersion":1}))).unwrap();
        let model = |name: &str| {
            json!({
                "id":"m","category":"model","type":"select","currentValue":name,
                "options":[{"group":"local","options":[{"value":"example/new"}]}]
            })
        };
        let effort = |level: &str| {
            json!({
                "id":"r","category":"thought_level","type":"select","currentValue":level,
                "options":[{"value":"low"},{"value":"high"}]
            })
        };
        let answer = receive(
            &mut client,
            response(
                2,
                json!({
                    "sessionId":"session","configOptions":[model("old")]
                }),
            ),
        )
        .unwrap()
        .reply
        .unwrap();
        assert_eq!(answer["method"], "session/set_config_option");
        assert_eq!(answer["id"], 3);
        assert_eq!(
            answer["params"],
            json!({"sessionId":"session","configId":"m","value":"example/new"})
        );
        let answer = receive(
            &mut client,
            response(
                3,
                json!({
                    "configOptions":[model("example/new"),effort("low")]
                }),
            ),
        )
        .unwrap()
        .reply
        .unwrap();
        assert_eq!(answer["method"], "session/set_config_option");
        assert_eq!(answer["id"], 4);
        assert_eq!(answer["params"]["configId"], "r");
        assert_eq!(answer["params"]["value"], "high");
        let prompt = receive(
            &mut client,
            response(
                4,
                json!({
                    "configOptions":[model("example/new"),effort("high")]
                }),
            ),
        )
        .unwrap()
        .reply
        .unwrap();
        assert_eq!(prompt["id"], 5);
        assert_eq!(prompt["method"], "session/prompt");
        assert!(
            receive(&mut client, response(5, json!({"stopReason":"end_turn"})))
                .unwrap()
                .done
        );
    }

    #[test]
    fn rejects_unavailable_or_mislabelled_choices_before_sending() {
        for options in [
            json!([]),
            json!([{"id":"model","category":"mode","type":"select","options":[{"value":"abc"}]}]),
            json!([{"id":"model","category":"model","type":"select","options":[{"value":"other"}]}]),
        ] {
            let mut client = Acp::new();
            client.model = "abc".into();
            receive(&mut client, response(1, json!({"protocolVersion":1}))).unwrap();
            assert!(
                receive(
                    &mut client,
                    response(2, json!({"sessionId":"s","configOptions":options}))
                )
                .unwrap_err()
                .contains("模型")
            );
        }
        let mut client = Acp::new();
        client.effort = "high".into();
        receive(&mut client, response(1, json!({"protocolVersion":1}))).unwrap();
        assert!(
            receive(&mut client, response(2, json!({"sessionId":"s"})))
                .unwrap_err()
                .contains("推理强度")
        );
    }

    #[test]
    fn keeps_provider_ids_opaque_and_effort_choices_fresh() {
        let old = r#"["api","model"]"#;
        let new = r#"["other", "model"]"#;
        let mut client = Acp::new();
        client.model = new.to_owned();
        client.effort = "off".into();
        let run = |c: &mut Acp, id, result| c.receive(&response(id, result), cwd(), None).unwrap();
        run(&mut client, 1, json!({"protocolVersion":1}));
        let options = |id, effort, levels: &[&str]| {
            json!({
            "sessionId":"s","configOptions":[
                {"id":"model","category":"model","type":"select","currentValue":id,"options":[
                    {"name":"API","options":[{"value":old, "name":"Model 1"}]},
                    {"name":"Account","options":[{"value":new,"name":"Model 1"},{"value":old},{"value":"sk-private"}]}
                ]},
                {"id":"reasoning_effort","category":"thought_level","type":"select","currentValue":effort,
                 "options":levels.iter().map(|v|json!({"value":v})).collect::<Vec<_>>()}
            ]})
        };
        let set = run(&mut client, 2, options(old, "max", &["max"]))
            .reply
            .unwrap();
        assert_eq!(set["params"]["value"], new);
        let set = run(&mut client, 3, options(new, "high", &["off", "high"]))
            .reply
            .unwrap();
        assert_eq!(set["params"]["value"], "off");
        let done = run(&mut client, 4, options(new, "off", &["off", "high", "-x"]));
        assert!(done.done && done.reply.is_none());
        let actual = client.options.unwrap();
        assert_eq!(actual.ids, [old, new]);
        assert_eq!(actual.label(new), "Account · Model 1");
        assert_eq!(actual.current, new);
        assert_eq!(actual.current_effort, "off");
        assert_eq!(actual.efforts, ["off", "high"]);
        assert_eq!(
            model_label(r"builtin:bigmodel\GLM-5.3"),
            "builtin:bigmodel · GLM-5.3"
        );
        for bad in [
            r#"["user","sk-example"]"#,
            r#"["x","--flag"]"#,
            r#"["x","a","b"]"#,
            r"x\--flag",
            r#"["x","a\nb"]"#,
        ] {
            assert!(!valid_model(bad), "{bad:?}");
        }
    }

    #[test]
    fn zcode_stops_before_prompt_if_plan_mode_is_not_confirmed() {
        for mode in ["yolo", "guarded", "plan", ""] {
            let mut client = Acp::new();
            client.require_plan = true;
            receive(&mut client, response(1, json!({"protocolVersion":1}))).unwrap();
            let mut result = json!({"sessionId":"s"});
            if !mode.is_empty() {
                result["modes"] = json!({"currentModeId":mode});
            }
            let step = receive(&mut client, response(2, result));
            if mode == "plan" {
                assert_eq!(step.unwrap().reply.unwrap()["method"], "session/prompt");
            } else {
                assert!(step.unwrap_err().contains("plan"));
            }
        }
    }

    #[test]
    fn probes_legacy_model_without_sending_a_prompt() {
        let mut client = Acp::new();
        client.model = "abc".into();
        client
            .receive(
                &response(
                    1,
                    json!({"protocolVersion":1,"agentInfo":{"version":"v1.2.3 private"}}),
                ),
                cwd(),
                None,
            )
            .unwrap();
        let set = client.receive(&response(2,json!({
            "sessionId":"s","models":{"currentModelId":"def","availableModels":[{"modelId":"abc"}]}
        })),cwd(),None).unwrap().reply.unwrap();
        assert_eq!(set["method"], "session/set_model");
        assert_eq!(set["params"]["modelId"], "abc");
        let last = client
            .receive(&response(3, json!({})), cwd(), None)
            .unwrap();
        let options = client.options.unwrap();
        assert_eq!(options.ids, ["abc"]);
        assert_eq!(options.current, "abc");
        assert!(last.done && last.reply.is_none());
        assert_eq!(last.text, "ACP v1 会话已建立 · 版本 1.2.3");
    }
}
