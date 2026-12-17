//! Durable options only. Assistant sessions, diagnostic output and authentication
//! belong to the open window or the external assistant, never to profile-v1.
use crate::assistant::Provider;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AssistantPrefs {
    // Product identifiers.
    pub default: String,
    pub hidden: HashSet<String>,
    pub methods: HashMap<String, String>,
    // Connection identifiers. Native and ACP connections can have different
    // executables, model IDs and option names.
    pub paths: HashMap<String, String>,
    pub models: HashMap<String, String>,
    pub efforts: HashMap<String, String>,
    pub custom_name: String,
    pub custom_args: String,
}

impl AssistantPrefs {
    pub fn configure(&self, mut provider: Provider) -> Provider {
        provider.model = self
            .models
            .get(provider.method)
            .cloned()
            .unwrap_or_default();
        provider.effort = self
            .efforts
            .get(provider.method)
            .cloned()
            .unwrap_or_default();
        provider
    }

    pub fn visible(&self, all: &[Provider]) -> Vec<Provider> {
        let mut seen = HashSet::new();
        let mut visible: Vec<_> = all
            .iter()
            .filter(|p| !self.hidden.contains(p.id))
            // A missing explicitly chosen connection must not silently redirect
            // future requests to a different process.
            .filter(|p| self.methods.get(p.id).is_none_or(|m| m == p.method))
            .filter(|p| seen.insert(p.id))
            .map(|p| self.configure(p.clone()))
            .collect();
        visible.sort_by_key(|p| p.id != self.default);
        visible
    }

    pub fn set_hidden(&mut self, id: &str, hidden: bool) {
        if hidden {
            self.hidden.insert(id.to_owned());
            if self.default == id {
                self.default.clear();
            }
        } else {
            self.hidden.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;

    #[test]
    fn profile_round_trip_preserves_assistant_choices_without_login_or_transcript() {
        let mut profile: Profile = serde_json::from_str(
            r#"{"preferences":{"density":"compact","assistants":{"default":"codex","token":"private","history":"conversation","models":{"codex":"custom-v1"}}}}"#,
        ).unwrap();
        let prefs = &mut profile.preferences.assistants;
        prefs.methods.insert("codex".into(), "codex-acp".into());
        prefs.paths.insert("codex-acp".into(), "/bin/tool".into());
        prefs.efforts.insert("codex".into(), "high".into());
        prefs.set_hidden("claude", true);
        let encoded = serde_json::to_string(&profile).unwrap();
        assert!(!encoded.contains("private") && !encoded.contains("conversation"));
        let restored: Profile = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored.preferences, profile.preferences);
        let prefs = &mut profile.preferences.assistants;
        prefs.set_hidden("codex", true);
        assert!(prefs.default.is_empty());
        let old: Profile = serde_json::from_str(r#"{"preferences":{"mode":"dark"}}"#).unwrap();
        assert_eq!(old.preferences.assistants, AssistantPrefs::default());
    }
}
