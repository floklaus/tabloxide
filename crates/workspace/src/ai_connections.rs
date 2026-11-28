//! The AI connections of the user. An AI connection is one account of an AI
//! service: a name, the service, and the models that the assistant shows. The API
//! key of a connection is in the credential store, not here.

use crate::WorkspaceError;
use serde::{Deserialize, Serialize};

/// The identifier of the connection that has the API key of the versions before
/// the AI connections existed. Thus that key stays in its entry of the credential
/// store.
pub const FIRST_AI_CONNECTION_ID: &str = "anthropic";
/// The name of the first connection.
pub const FIRST_AI_CONNECTION_NAME: &str = "Claude";
/// The maximum number of characters of the name of a connection.
pub const MAX_AI_CONNECTION_NAME_CHARS: usize = 60;
/// A new connection shows this number of the newest models of the service.
pub const FIRST_SHOWN_MODELS: usize = 4;
/// The largest number of connections. More is a mistake, not a use.
pub const MAX_AI_CONNECTIONS: usize = 50;

/// The AI services that the application can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "kebab-case")]
pub enum AiProvider {
    /// The Claude API of Anthropic, with an API key.
    #[default]
    Anthropic,
}

/// One AI connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AiConnection {
    /// The identifier. A new connection has an empty identifier until the store
    /// gives it one.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub provider: AiProvider,
    /// The identifiers of the models that the assistant shows.
    #[serde(default)]
    pub shown_models: Vec<String>,
    /// The model of a new conversation. `None` until the application has the first
    /// list of models of the service.
    #[serde(default)]
    pub default_model: Option<String>,
    /// `true` if a model that is new in the list of the service shows automatically.
    #[serde(default)]
    pub show_new_models: bool,
}

/// The AI connections and the default connection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConnections {
    pub connections: Vec<AiConnection>,
    /// The connection of a new conversation.
    pub default_id: Option<String>,
    /// The number of the next identifier. An identifier is never used again, so
    /// that a new connection cannot get the API key of a removed one.
    next_number: u32,
}

fn invalid(message: &str) -> WorkspaceError {
    WorkspaceError::InvalidAiConnection(message.to_owned())
}

/// Removes repeated identifiers and empty ones. The sequence stays.
fn unique(ids: Vec<String>) -> Vec<String> {
    let mut result: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !id.is_empty() && !result.contains(&id) {
            result.push(id);
        }
    }
    result
}

impl AiConnection {
    /// Puts each value in its permitted form. The default model is always one of
    /// the shown models.
    fn normalized(mut self) -> Result<Self, WorkspaceError> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() {
            return Err(invalid("Enter a name for the AI connection."));
        }
        if self.name.chars().count() > MAX_AI_CONNECTION_NAME_CHARS {
            return Err(invalid(
                "The name of the AI connection is too long. The limit is 60 characters.",
            ));
        }
        self.shown_models = unique(self.shown_models);
        let is_shown = self
            .default_model
            .as_ref()
            .is_some_and(|model| self.shown_models.contains(model));
        if !is_shown {
            self.default_model = self.shown_models.first().cloned();
        }
        Ok(self)
    }
}

impl AiConnections {
    /// The connections of a user who has the API key of an earlier version: one
    /// connection with the model of the earlier preferences.
    #[must_use]
    pub fn first(default_model: &str, shown_models: &[&str]) -> Self {
        let mut shown: Vec<String> = shown_models.iter().map(|id| (*id).to_owned()).collect();
        if !shown.iter().any(|id| id == default_model) {
            shown.insert(0, default_model.to_owned());
        }
        Self {
            connections: vec![AiConnection {
                id: FIRST_AI_CONNECTION_ID.to_owned(),
                name: FIRST_AI_CONNECTION_NAME.to_owned(),
                provider: AiProvider::Anthropic,
                shown_models: shown,
                default_model: Some(default_model.to_owned()),
                show_new_models: true,
            }],
            default_id: Some(FIRST_AI_CONNECTION_ID.to_owned()),
            next_number: 1,
        }
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&AiConnection> {
        self.connections.iter().find(|item| item.id == id)
    }

    /// Returns the connection of a new conversation.
    #[must_use]
    pub fn default_connection(&self) -> Option<&AiConnection> {
        self.default_id.as_deref().and_then(|id| self.get(id))
    }

    fn new_id(&mut self) -> String {
        loop {
            self.next_number = self.next_number.saturating_add(1);
            let id = format!("ai-{}", self.next_number);
            if self.get(&id).is_none() {
                return id;
            }
        }
    }

    /// Adds `connection`, or replaces the connection with the same identifier. A
    /// connection with an empty identifier is new and gets an identifier. The first
    /// connection becomes the default connection. Returns the identifier.
    ///
    /// # Errors
    ///
    /// Returns an error if the name is not valid, if the identifier is not known,
    /// or if the store is full.
    pub fn save(&mut self, connection: AiConnection) -> Result<String, WorkspaceError> {
        let mut connection = connection.normalized()?;
        if connection.id.is_empty() {
            if self.connections.len() >= MAX_AI_CONNECTIONS {
                return Err(invalid(
                    "The application has the maximum number of AI connections.",
                ));
            }
            connection.id = self.new_id();
            self.connections.push(connection.clone());
        } else {
            let Some(stored) = self
                .connections
                .iter_mut()
                .find(|item| item.id == connection.id)
            else {
                return Err(invalid("The AI connection does not exist."));
            };
            // The service of a connection does not change. Its key is for one service.
            connection.provider = stored.provider;
            *stored = connection.clone();
        }
        if self.default_connection().is_none() {
            self.default_id = Some(connection.id.clone());
        }
        Ok(connection.id)
    }

    /// Removes the connection. If it was the default connection, the first of the
    /// other connections becomes the default. Returns `false` for an unknown identifier.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.connections.len();
        self.connections.retain(|item| item.id != id);
        if self.default_connection().is_none() {
            self.default_id = self.connections.first().map(|item| item.id.clone());
        }
        self.connections.len() != before
    }

    /// Makes the connection the default. Returns `false` for an unknown identifier.
    pub fn set_default(&mut self, id: &str) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.default_id = Some(id.to_owned());
        true
    }

    /// Uses a list of models of the service for the connection. `model_ids` has the
    /// newest model first, and `new_ids` are the models that the list before did not
    /// have.
    ///
    /// - A connection without a default model shows the newest models, and the
    ///   newest one is its default model.
    /// - A connection that shows new models automatically also shows `new_ids`.
    ///
    /// Returns `true` if the connection changed.
    pub fn apply_models(&mut self, id: &str, model_ids: &[String], new_ids: &[String]) -> bool {
        let Some(connection) = self.connections.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        let before = connection.clone();
        if connection.default_model.is_none() {
            connection.shown_models = model_ids.iter().take(FIRST_SHOWN_MODELS).cloned().collect();
            connection.default_model = connection.shown_models.first().cloned();
        } else if connection.show_new_models {
            for model in new_ids {
                if model_ids.contains(model) && !connection.shown_models.contains(model) {
                    connection.shown_models.push(model.clone());
                }
            }
        }
        *connection != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_connection(name: &str) -> AiConnection {
        AiConnection {
            id: String::new(),
            name: name.to_owned(),
            provider: AiProvider::Anthropic,
            shown_models: Vec::new(),
            default_model: None,
            show_new_models: true,
        }
    }

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn the_first_new_connection_gets_an_identifier_and_becomes_the_default() {
        let mut store = AiConnections::default();

        let first = store.save(new_connection("  Claude  ")).unwrap();
        let second = store.save(new_connection("Team")).unwrap();

        assert_eq!(first, "ai-1");
        assert_eq!(second, "ai-2");
        assert_eq!(store.get("ai-1").unwrap().name, "Claude");
        assert_eq!(store.default_connection().unwrap().id, "ai-1");
    }

    #[test]
    fn an_identifier_is_not_used_again_after_a_removal() {
        let mut store = AiConnections::default();
        store.save(new_connection("One")).unwrap();
        let removed = store.save(new_connection("Two")).unwrap();

        assert!(store.remove(&removed));
        let next = store.save(new_connection("Three")).unwrap();

        assert_eq!(next, "ai-3");
    }

    #[test]
    fn a_name_that_is_empty_or_too_long_is_refused() {
        let mut store = AiConnections::default();

        let empty = store.save(new_connection("   ")).unwrap_err();
        let long = store.save(new_connection(&"x".repeat(61))).unwrap_err();

        assert_eq!(empty.to_string(), "Enter a name for the AI connection.");
        assert!(long.to_string().contains("too long"));
        assert!(store.connections.is_empty());
    }

    #[test]
    fn a_save_with_an_unknown_identifier_is_refused() {
        let mut store = AiConnections::default();
        let mut connection = new_connection("Claude");
        connection.id = "ai-9".to_owned();

        let error = store.save(connection).unwrap_err();

        assert_eq!(error.to_string(), "The AI connection does not exist.");
    }

    #[test]
    fn the_default_model_is_always_a_shown_model() {
        let mut store = AiConnections::default();
        let mut connection = new_connection("Claude");
        connection.shown_models = ids(&["b", "a", "b", ""]);
        connection.default_model = Some("c".to_owned());

        let id = store.save(connection).unwrap();

        let stored = store.get(&id).unwrap();
        assert_eq!(stored.shown_models, ids(&["b", "a"]));
        assert_eq!(stored.default_model.as_deref(), Some("b"));
    }

    #[test]
    fn the_removal_of_the_default_connection_moves_the_default() {
        let mut store = AiConnections::default();
        let first = store.save(new_connection("One")).unwrap();
        let second = store.save(new_connection("Two")).unwrap();

        assert!(store.remove(&first));
        assert_eq!(store.default_id.as_deref(), Some(second.as_str()));
        assert!(store.remove(&second));
        assert_eq!(store.default_id, None);
        assert!(!store.remove("ai-7"));
    }

    #[test]
    fn set_default_needs_a_known_connection() {
        let mut store = AiConnections::default();
        store.save(new_connection("One")).unwrap();
        let second = store.save(new_connection("Two")).unwrap();

        assert!(store.set_default(&second));
        assert!(!store.set_default("ai-7"));
        assert_eq!(store.default_id.as_deref(), Some(second.as_str()));
    }

    #[test]
    fn the_first_list_of_models_shows_the_four_newest_models() {
        let mut store = AiConnections::default();
        let id = store.save(new_connection("Claude")).unwrap();
        let models = ids(&["m6", "m5", "m4", "m3", "m2", "m1"]);

        assert!(store.apply_models(&id, &models, &[]));

        let stored = store.get(&id).unwrap();
        assert_eq!(stored.shown_models, ids(&["m6", "m5", "m4", "m3"]));
        assert_eq!(stored.default_model.as_deref(), Some("m6"));
    }

    #[test]
    fn a_later_list_adds_only_the_new_models_and_only_if_the_connection_wants_them() {
        let mut store = AiConnections::default();
        let id = store.save(new_connection("Claude")).unwrap();
        store.apply_models(&id, &ids(&["m2", "m1"]), &[]);
        let models = ids(&["m3", "m2", "m1"]);

        assert!(store.apply_models(&id, &models, &ids(&["m3", "gone"])));
        assert_eq!(
            store.get(&id).unwrap().shown_models,
            ids(&["m2", "m1", "m3"])
        );
        assert!(!store.apply_models(&id, &models, &ids(&["m3"])));

        let mut manual = store.get(&id).unwrap().clone();
        manual.show_new_models = false;
        store.save(manual).unwrap();
        let models = ids(&["m4", "m3", "m2", "m1"]);
        assert!(!store.apply_models(&id, &models, &ids(&["m4"])));
    }

    #[test]
    fn the_first_connection_keeps_the_model_of_the_earlier_preferences() {
        let store = AiConnections::first("claude-haiku-5-5", &["claude-opus-5-5"]);

        let connection = store.default_connection().unwrap();
        assert_eq!(connection.id, FIRST_AI_CONNECTION_ID);
        assert_eq!(
            connection.default_model.as_deref(),
            Some("claude-haiku-5-5")
        );
        assert_eq!(
            connection.shown_models,
            ids(&["claude-haiku-5-5", "claude-opus-5-5"])
        );
    }

    #[test]
    fn the_service_of_a_stored_connection_does_not_change_and_the_text_form_is_stable() {
        let mut store = AiConnections::default();
        let id = store.save(new_connection("Claude")).unwrap();

        let json = serde_json::to_string(&store).unwrap();
        let read: AiConnections = serde_json::from_str(&json).unwrap();

        assert_eq!(read, store);
        assert!(json.contains("\"provider\":\"anthropic\""));
        assert_eq!(read.get(&id).unwrap().provider, AiProvider::Anthropic);
    }
}
