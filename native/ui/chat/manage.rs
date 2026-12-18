//! Assistant preferences and explicit, window-local diagnostics.
use super::*;
use crate::profile::AssistantPrefs;
use std::collections::HashMap;

mod view;

#[derive(Default)]
pub(super) struct Management {
    editor: Option<Editor>,
    pub(super) cached_dsh: Option<PathBuf>,
    pub(super) agy_desktop: bool,
    agy_install: Option<Install>,
    agy_message: Option<Result<String, String>>,
    checks: HashMap<&'static str, Check>,
    testing: Option<Testing>,
    confirm: Option<Provider>,
}

struct Install(crate::tools::Cancel);

impl Drop for Install {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

struct Testing {
    login: bool,
    provider: Provider,
    live: bool,
    run: Running,
    reply: String,
    models: assistant::ModelOptions,
}

struct Check {
    provider: Provider,
    probe: Option<String>,
    models: assistant::ModelOptions,
    replied: bool,
    error: Option<String>,
}

impl Check {
    fn status(&self) -> &'static str {
        match self.error.as_deref() {
            Some(e) if e.starts_with("请先登录") => "需登录",
            Some(_) => "连接失败",
            None if self.replied => "已回复",
            None if self.probe.is_some() => "已验证程序",
            None => "已检测到",
        }
    }
}

impl Management {
    fn checked(&self, provider: &Provider) -> Option<&Check> {
        self.checks
            .get(provider.method)
            .filter(|s| s.provider == *provider)
    }

    pub(super) fn status(&self, provider: &Provider) -> &'static str {
        if self
            .testing
            .as_ref()
            .is_some_and(|t| t.provider == *provider)
        {
            return "检测中";
        }
        self.checked(provider).map_or("已检测到", Check::status)
    }

    fn update_check(&mut self, provider: &Provider) -> &mut Check {
        let result = self.checks.entry(provider.method).or_insert_with(|| Check {
            provider: provider.clone(),
            probe: None,
            models: Default::default(),
            replied: false,
            error: None,
        });
        if result.provider != *provider {
            if result.provider.executable != provider.executable
                || result.provider.args != provider.args
            {
                result.models = Default::default();
            }
            result.probe = None;
            result.models.current.clear();
            result.models.current_effort.clear();
            result.provider = provider.clone();
            result.replied = false;
            result.error = None;
        }
        result
    }

    pub(super) fn record(&mut self, provider: &Provider, error: Option<&str>) {
        let result = self.update_check(provider);
        result.replied = error.is_none();
        result.error = error.map(str::to_owned);
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(test) = self.testing.as_mut() else {
            return false;
        };
        for _ in 0..128 {
            let error = match test.run.events.try_recv() {
                Ok(Event::Models(models)) => {
                    test.models = models;
                    continue;
                }
                Ok(Event::Delta(chunk)) => {
                    if test.reply.len() < 512 {
                        test.reply.extend(chunk.chars().take(256));
                    }
                    continue;
                }
                Ok(Event::Finished(result)) => result.err(),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Some("连接中断".into()),
            };
            let test = self.testing.take().unwrap();
            let result = self.update_check(&test.provider);
            if test.live {
                result.error = error.or_else(|| {
                    test.reply
                        .trim()
                        .is_empty()
                        .then(|| "助手没有返回内容".to_owned())
                });
                result.replied = result.error.is_none();
            } else {
                result.models = test.models;
                result.probe = error.is_none().then_some(test.reply);
                if error.is_some() {
                    result.replied = false;
                }
                result.error = error;
            }
            return true;
        }
        false
    }
}

#[derive(Clone, Default, PartialEq)]
struct Options {
    name: String,
    args: String,
    path: String,
    model: String,
    effort: String,
}

impl Options {
    fn load(prefs: &AssistantPrefs, method: &str) -> Self {
        let custom = method == "custom-acp";
        Self {
            name: if custom {
                prefs.custom_name.clone()
            } else {
                String::new()
            },
            args: if custom {
                prefs.custom_args.clone()
            } else {
                String::new()
            },
            path: prefs.paths.get(method).cloned().unwrap_or_default(),
            model: prefs.models.get(method).cloned().unwrap_or_default(),
            effort: prefs.efforts.get(method).cloned().unwrap_or_default(),
        }
    }

    fn save(self, prefs: &mut AssistantPrefs, method: &str) {
        if method == "custom-acp" {
            prefs.custom_name = self.name;
            prefs.custom_args = self.args;
        }
        for (map, value) in [
            (&mut prefs.paths, self.path),
            (&mut prefs.models, self.model),
            (&mut prefs.efforts, self.effort),
        ] {
            if value.is_empty() {
                map.remove(method);
            } else {
                map.insert(method.to_owned(), value);
            }
        }
    }
}

struct Editor {
    product: usize,
    method: &'static str,
    original_method: &'static str,
    saved_method: Option<String>,
    initial: Options,
    name: Entity<InputState>,
    args: Entity<InputState>,
    path: Entity<InputState>,
    model: Entity<InputState>,
    effort: String,
    choosing_model: bool,
    confirm_install: bool,
    busy: bool,
    error: Option<String>,
}

impl Editor {
    fn read(&self, cx: &App) -> Options {
        Options {
            name: self.name.read(cx).value().trim().to_string(),
            args: self.args.read(cx).value().trim().to_string(),
            path: self.path.read(cx).value().trim().to_string(),
            model: self.model.read(cx).value().trim().to_string(),
            effort: self.effort.clone(),
        }
    }
}

fn preferred(index: usize, prefs: &AssistantPrefs, found: &[Provider]) -> &'static str {
    let product = assistant::CATALOG[index];
    let id = product.id;
    let Some(acp) = product.adapter() else {
        return id;
    };
    match prefs.methods.get(id) {
        Some(method) if method == acp => acp,
        Some(_) => id,
        None => found.iter().find(|p| p.id == id).map_or(id, |p| p.method),
    }
}

impl Files {
    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn demo_assistant_settings(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut program = assistant::fixture();
        program.id = "codex";
        program.method = "codex";
        program.label = "Codex".into();
        program.executable = PathBuf::from(if cfg!(windows) {
            r"C:\FilepaceTests\codex.exe"
        } else {
            "/opt/homebrew/bin/codex"
        });
        self.chat.scanning = false;
        self.chat.all_providers = vec![program.clone()];
        self.select_assistant(0, Some("codex"), w, cx);
        self.check_assistant(program.clone(), false, cx);
        assert!(self.chat.management.poll());
        self.chat.management.update_check(&program).models.ids =
            vec!["example-small".into(), "example-large".into()];
        assert_eq!(self.chat.management.status(&program), "已验证程序");
        self.check_assistant(program.clone(), true, cx);
        assert!(self.chat.management.testing.is_none());
        self.check_assistant(program.clone(), true, cx);
        assert!(self.chat.management.poll());
        assert_eq!(self.chat.management.status(&program), "已回复");
        program.model = "changed-model".into();
        assert_eq!(self.chat.management.status(&program), "已检测到");
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn demo_antigravity_desktop(&mut self) {
        self.chat.management.agy_desktop = true;
        self.chat.scanning = false;
        self.chat.all_providers.retain(|p| p.id != "antigravity");
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn demo_model_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let provider = assistant::fixture_deepseek();
        let i = assistant::CATALOG
            .iter()
            .position(|p| p.id == provider.id)
            .unwrap();
        self.chat.scan_id += 1;
        self.chat.scanning = false;
        self.chat.all_providers = vec![provider.clone()];
        self.select_assistant(i, None, w, cx);
        let options = self.chat.management.update_check(&provider);
        options.probe = Some("ACP v1 会话已建立".into());
        let first = r#"["deepseek-official","deepseek-v4-flash"]"#.to_owned();
        let second = r#"["deepseek-official","deepseek-v4-pro"]"#.to_owned();
        options.models = assistant::ModelOptions {
            ids: vec![first.clone(), second.clone()],
            labels: HashMap::from([
                (first.clone(), "DeepSeek API · DeepSeek-V4-Flash".into()),
                (second, "DeepSeek API · DeepSeek-V4-Pro".into()),
            ]),
            current: first,
            efforts: ["off", "low", "high", "max"].map(str::to_owned).to_vec(),
            current_effort: "high".into(),
        };
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn demo_model_chosen(&self, cx: &App) {
        let options = self.chat.management.editor.as_ref().unwrap().read(cx);
        assert_eq!(options.model, r#"["deepseek-official","deepseek-v4-pro"]"#);
        assert_eq!(options.effort, "off");
    }

    pub(in crate::ui) fn open_assistants(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let active = self.chat.providers.get(self.chat.active);
        let preferred = self
            .shared
            .borrow()
            .profile
            .preferences
            .assistants
            .default
            .clone();
        let id = active.map_or(preferred.as_str(), |p| p.id);
        let index = assistant::CATALOG
            .iter()
            .position(|item| item.id == id)
            .unwrap_or(0);
        self.panel = Panel::Settings(SettingsPage::Assistants);
        self.select_assistant(index, None, w, cx);
        self.refresh_assistants(cx);
    }

    fn select_assistant(
        &mut self,
        product: usize,
        method: Option<&'static str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (method, original_method, saved_method, initial) = {
            let app = self.shared.borrow();
            let prefs = &app.profile.preferences.assistants;
            let original = preferred(product, prefs, &self.chat.all_providers);
            let method = method.unwrap_or(original);
            let saved = prefs.methods.get(assistant::CATALOG[product].id).cloned();
            (method, original, saved, Options::load(prefs, method))
        };
        let mut field = |hint: &'static str, value: &str| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(hint)
                    .default_value(value.to_owned())
            });
            cx.subscribe_in(&input, w, |this, _, event: &InputEvent, w, cx| {
                if !matches!(this.panel, Panel::Settings(SettingsPage::Assistants)) {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => this.save_assistant(false, w, cx),
                    InputEvent::Change => {
                        if let Some(edit) = &mut this.chat.management.editor {
                            edit.error = None;
                            edit.confirm_install = false;
                        }
                        this.chat.management.confirm = None;
                        cx.notify();
                    }
                    _ => {}
                }
            })
            .detach();
            input
        };
        self.chat.management.confirm = None;
        self.chat.management.editor = Some(Editor {
            product,
            method,
            original_method,
            saved_method,
            name: field("例如 我的本地助手", &initial.name),
            args: field("例如 --profile acp，或输入 JSON 字符串数组", &initial.args),
            path: field(
                if method == "custom-acp" {
                    "本机 ACP 程序的绝对路径"
                } else {
                    "留空自动检测，或填入程序的绝对路径"
                },
                &initial.path,
            ),
            model: field("留空使用默认模型，或填写模型 ID", &initial.model),
            effort: initial.effort.clone(),
            initial,
            choosing_model: false,
            confirm_install: false,
            busy: false,
            error: None,
        });
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn apply_assistant_settings(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut AssistantPrefs),
    ) {
        {
            let mut app = self.shared.borrow_mut();
            change(&mut app.profile.preferences.assistants);
            app.writer.schedule();
        }
        self.chat.management.confirm = None;
        self.refresh_assistants(cx);
        cx.refresh_windows();
    }

    fn browse_assistant(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.chat.management.editor.as_ref() else {
            return;
        };
        let field = editor.path.clone();
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择助手的命令行程序".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let selected = match picker.await {
                Ok(Ok(Some(files))) => files
                    .into_iter()
                    .next()
                    .and_then(|p| p.into_os_string().into_string().ok())
                    .ok_or_else(|| "请选择路径为有效文字的程序".to_string()),
                Ok(Err(error)) => Err(error.to_string()),
                _ => return,
            };
            let _ = this.update_in(cx, |this, w, cx| {
                if matches!(this.panel, Panel::Settings(SettingsPage::Assistants))
                    && let Some(edit) = &mut this.chat.management.editor
                    && edit.path == field
                {
                    match selected {
                        Ok(path) => field.update(cx, |state, cx| state.set_value(path, w, cx)),
                        Err(e) => edit.error = Some(e),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn save_assistant(
        &mut self,
        close: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.chat.management.editor.as_mut() else {
            return;
        };
        if edit.busy {
            return;
        }
        let options = edit.read(cx);
        if options == edit.initial && edit.method == edit.original_method {
            if close {
                self.dismiss(w, cx);
            }
            return;
        }
        if edit.method == "custom-acp" && options != Options::default() {
            if options.path.is_empty() {
                edit.error = Some("请选择本机的 ACP 程序。".into());
                cx.notify();
                return;
            }
            if let Err(e) = assistant::custom_arguments(&options.name, &options.args) {
                edit.error = Some(e);
                cx.notify();
                return;
            }
        }
        if let Err(e) = assistant::CATALOG[edit.product].validate_model(edit.method, &options.model)
        {
            edit.error = Some(e);
            cx.notify();
            return;
        }
        if edit.method != edit.original_method
            && options.path.is_empty()
            && !self
                .chat
                .all_providers
                .iter()
                .any(|a| a.method == edit.method)
        {
            edit.error = Some("未找到这个程序，请指定路径或放弃更改。".into());
            cx.notify();
            return;
        }
        let field = edit.path.clone();
        let method = edit.method;
        let product = edit.product;
        let validate = !options.path.is_empty() && options.path != edit.initial.path;
        edit.busy = true;
        cx.notify();
        let path = options.path.clone();
        let checked = cx.background_executor().spawn(async move {
            if validate {
                assistant::validate_path(&path)?;
            }
            Ok::<(), String>(())
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = checked.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(edit) = this.chat.management.editor.as_mut() else {
                    return;
                };
                if edit.path != field
                    || !matches!(this.panel, Panel::Settings(SettingsPage::Assistants))
                {
                    return;
                }
                edit.busy = false;
                if edit.read(cx) != options {
                    cx.notify();
                    return;
                }
                if let Err(error) = result {
                    edit.error = Some(error);
                    cx.notify();
                    return;
                }
                let id = assistant::CATALOG[product].id;
                let stale = {
                    let desktop = this.shared.borrow();
                    let prefs = &desktop.profile.preferences.assistants;
                    edit.initial != Options::load(prefs, method)
                        || edit.saved_method.as_ref() != prefs.methods.get(id)
                };
                if stale {
                    edit.error = Some("其他窗口已更新设置，请重新选择助手。".into());
                    cx.notify();
                    return;
                }
                this.apply_assistant_settings(cx, |prefs| {
                    if assistant::CATALOG[product].adapter().is_some() {
                        prefs.methods.insert(id.into(), method.into());
                    }
                    if method == "custom-acp" && options == Options::default() {
                        if prefs.default == id {
                            prefs.default.clear();
                        }
                        prefs.hidden.remove(id);
                    }
                    options.save(prefs, method);
                });
                if close {
                    this.dismiss(w, cx)
                } else {
                    this.select_assistant(product, Some(method), w, cx)
                }
            });
        })
        .detach();
    }
}

impl Files {
    fn install_antigravity(&mut self, cx: &mut Context<Self>) {
        let manager = &mut self.chat.management;
        let Some(edit) = &mut manager.editor else {
            return;
        };
        if self.chat.scanning
            || edit.method != "antigravity"
            || manager.agy_install.is_some()
            || !edit.read(cx).path.is_empty()
            || edit.read(cx) != edit.initial
            || self
                .chat
                .all_providers
                .iter()
                .any(|p| p.id == "antigravity")
        {
            return;
        }
        if !edit.confirm_install {
            edit.confirm_install = true;
            manager.agy_message = None;
            cx.notify();
            return;
        }
        edit.confirm_install = false;
        if cfg!(feature = "ui-smoke") {
            return;
        }
        let dir = self.shared.borrow().dir.clone();
        let stop = crate::tools::Cancel::default();
        manager.agy_install = Some(Install(stop.clone()));
        let task = cx
            .background_executor()
            .spawn(async move { assistant::antigravity::install(&dir, &stop) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.chat.management.agy_install = None;
                this.chat.management.agy_message =
                    Some(result.map(|v| format!("CLI {v} 安装完成。请检查连接，按提示登录。")));
                this.refresh_assistants(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn login_antigravity(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if provider.method != "antigravity"
            || self.chat.scanning
            || self.chat.prefs != self.shared.borrow().profile.preferences.assistants
            || self.chat.management.testing.is_some()
        {
            return;
        }
        self.chat.management.confirm = None;
        self.chat.management.testing = Some(Testing {
            run: assistant::login_antigravity(provider.clone()),
            provider,
            login: true,
            live: false,
            reply: String::new(),
            models: Default::default(),
        });
        cx.notify();
    }

    fn check_assistant(&mut self, provider: Provider, live: bool, cx: &mut Context<Self>) {
        if self.chat.scanning
            || self.chat.prefs != self.shared.borrow().profile.preferences.assistants
        {
            return;
        }
        let manager = &mut self.chat.management;
        if manager.testing.is_some() {
            return;
        }
        if live && manager.confirm.as_ref() != Some(&provider) {
            manager.confirm = Some(provider);
        } else {
            manager.confirm = None;
            let run = if live {
                assistant::ask(
                    provider.clone(),
                    json!({"question":"连接测试，请只回答 OK。"}),
                    vec![],
                )
            } else {
                assistant::probe(provider.clone())
            };
            manager.testing = Some(Testing {
                login: false,
                provider,
                live,
                run,
                reply: String::new(),
                models: Default::default(),
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programs() -> Vec<Provider> {
        // Discovery only checks metadata. The test binary is never launched.
        let executable = std::env::current_exe()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let paths = ["codex", "claude", "codex-acp"]
            .into_iter()
            .map(|m| (m.to_string(), executable.clone()))
            .collect();
        assistant::discover_with(&paths)
            .into_iter()
            .filter(|p| paths.contains_key(p.method))
            .collect()
    }

    #[test]
    fn native_and_acp_choices_have_separate_settings_and_no_silent_fallback() {
        let all = programs();
        let mut prefs = AssistantPrefs::default();
        let shown = prefs.visible(&all);
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].method, "codex");
        prefs.methods.insert("codex".into(), "codex-acp".into());
        let options = Options {
            path: "/bin/tool".to_owned(),
            model: "custom-model".to_owned(),
            effort: "high".to_owned(),
            ..Options::default()
        };
        options.save(&mut prefs, "codex-acp");
        prefs.default = "claude".to_owned();
        let shown = prefs.visible(&all);
        assert_eq!(shown[0].id, "claude");
        assert_eq!(shown[1].method, "codex-acp");
        assert_eq!(shown[1].model, "custom-model");
        assert_eq!(shown[1].effort, "high");
        assert!(Options::load(&prefs, "codex").model.is_empty());
        prefs.set_hidden("claude", true);
        let mut gone = all;
        gone.retain(|p| p.method != "codex-acp");
        assert!(prefs.visible(&gone).is_empty());
        Options::default().save(&mut prefs, "codex-acp");
        assert!(prefs.paths.is_empty() && prefs.models.is_empty() && prefs.efforts.is_empty());
    }

    #[test]
    fn custom_preferences_round_trip_and_process_changes_clear_diagnostics() {
        let mut prefs = AssistantPrefs::default();
        let config = Options {
            name: "我的助手".into(),
            path: "/bin/tool".into(),
            args: r#"["--name","demo agent"]"#.into(),
            model: r#"["local","model"]"#.into(),
            effort: "off".into(),
        };
        config.clone().save(&mut prefs, "custom-acp");
        let encoded = serde_json::to_string(&prefs).unwrap();
        prefs = serde_json::from_str(&encoded).unwrap();
        assert!(config == Options::load(&prefs, "custom-acp"));
        Options::default().save(&mut prefs, "custom-acp");
        assert_eq!(prefs, AssistantPrefs::default());
        let mut p = programs().remove(0);
        let mut manager = Management::default();
        let check = manager.update_check(&p);
        check.models.ids.push("local".to_owned());
        check.models.current = "local".into();
        check.probe = Some("OK".into());
        p.model = "new".into();
        let check = manager.update_check(&p);
        assert!(check.models.current.is_empty() && check.probe.is_none());
        assert_eq!(check.models.ids, ["local"]);
        let old = sessions::Connection::from(&p);
        p.args.push("another-profile".into());
        assert_ne!(old, sessions::Connection::from(&p));
        assert!(manager.update_check(&p).models.ids.is_empty());
    }

    #[test]
    fn login_diagnosis_requires_an_explicit_authentication_error() {
        let mut manager = Management::default();
        let mut provider = programs().remove(0);
        assert_eq!(manager.status(&provider), "已检测到");
        manager.record(&provider, Some("请检查登录状态和可用额度"));
        assert_eq!(manager.status(&provider), "连接失败");
        manager.record(&provider, Some("请先登录 Codex"));
        assert_eq!(manager.status(&provider), "需登录");
        manager.record(&provider, None);
        assert_eq!(manager.status(&provider), "已回复");
        provider.executable = PathBuf::from("/another/program");
        assert_eq!(manager.status(&provider), "已检测到");
    }
}
