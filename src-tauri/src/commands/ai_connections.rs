//! The commands of the AI connections. An AI connection is one account of an AI
//! service. Its settings are in the local state of the application, and its API
//! key is in the credential store of the operating system.

use crate::commands::workspace::state_dir;
use crate::error::CommandError;
use crate::state::{AppState, blocking};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tabloxide_assistant::{ModelInfo, ModelList, ModelLister, ModelsResult, load_models};
use tabloxide_core::Secret;
use tabloxide_workspace::{
    AiConnection, AiConnections, AiProvider, FIRST_AI_CONNECTION_ID, FIRST_AI_CONNECTION_NAME,
    LocalState, SecretStore,
};
use tauri::{AppHandle, State};

/// The model of a request while the connection has no default model. This is the
/// time before the first list of models of the service.
pub(crate) const FALLBACK_MODEL: &str = "claude-opus-5-5";
/// The models that the versions before the AI connections offered. The first
/// connection of a user of such a version shows them.
const EARLIER_MODELS: [&str; 4] = [
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "claude-fable-5-2",
];

/// The entry of the credential store for the API key of a connection.
fn key_entry(id: &str) -> String {
    format!("assistant:{id}")
}

/// The cache entry for the list of models of a connection.
fn model_cache_key(id: &str) -> String {
    format!("assistant-models:{id}")
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| i64::try_from(time.as_secs()).unwrap_or(i64::MAX))
}

/// One AI connection as the UI shows it. It never has the API key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct AiConnectionView {
    pub connection: AiConnection,
    /// `true` if the credential store has an API key for the connection.
    pub has_key: bool,
    /// `true` for the connection of a new conversation.
    pub is_default: bool,
}

/// The model that the user selected for one conversation.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct ModelChoice {
    /// The identifier of the AI connection.
    pub connection_id: String,
    /// The identifier of the model.
    pub model: String,
}

/// What a request to the AI service needs from an AI connection.
#[derive(Debug, Clone)]
pub(crate) struct RequestTarget {
    pub api_key: Secret,
    /// The identifier of the model.
    pub model: String,
    /// The data of the model from the stored list. `None` if the list does not
    /// have the model, or if the application has no list.
    pub info: Option<ModelInfo>,
}

/// The stored AI connections with their API keys and their lists of models.
#[derive(Clone)]
pub(crate) struct AiStore {
    local: Arc<LocalState>,
    secrets: Arc<dyn SecretStore>,
}

impl AiStore {
    pub(crate) fn new(local: Arc<LocalState>, secrets: Arc<dyn SecretStore>) -> Self {
        Self { local, secrets }
    }

    /// Returns the AI connections. A user of an earlier version has an API key and
    /// no connection. That user gets one connection for the key, with the model of
    /// the earlier preferences.
    pub(crate) fn load(&self) -> Result<AiConnections, CommandError> {
        if let Some(stored) = self.local.load_ai_connections()? {
            return Ok(stored);
        }
        let earlier_key = self.secrets.get_entry(&key_entry(FIRST_AI_CONNECTION_ID))?;
        if earlier_key.is_none() {
            return Ok(AiConnections::default());
        }
        let model = self.local.load_preferences()?.assistant.model.id();
        let connections = AiConnections::first(model, &EARLIER_MODELS);
        self.local.save_ai_connections(&connections)?;
        Ok(connections)
    }

    fn views_of(&self, connections: &AiConnections) -> Result<Vec<AiConnectionView>, CommandError> {
        connections
            .connections
            .iter()
            .map(|connection| {
                Ok(AiConnectionView {
                    has_key: self
                        .secrets
                        .get_entry(&key_entry(&connection.id))?
                        .is_some(),
                    is_default: connections.default_id.as_deref() == Some(connection.id.as_str()),
                    connection: connection.clone(),
                })
            })
            .collect()
    }

    pub(crate) fn views(&self) -> Result<Vec<AiConnectionView>, CommandError> {
        self.views_of(&self.load()?)
    }

    /// Stores the key of a connection. A different key can have different models,
    /// thus the stored list of models goes.
    fn set_key(&self, id: &str, api_key: &Secret) -> Result<(), CommandError> {
        self.secrets.set_entry(&key_entry(id), api_key)?;
        Ok(self.local.delete_cache(&model_cache_key(id))?)
    }

    /// Adds a connection or changes one. `api_key` replaces the stored key. A new
    /// connection needs a key. `make_default` makes it the default connection.
    pub(crate) fn save(
        &self,
        connection: AiConnection,
        api_key: Option<&str>,
        make_default: bool,
    ) -> Result<Vec<AiConnectionView>, CommandError> {
        let api_key = api_key.map(str::trim).filter(|key| !key.is_empty());
        if connection.id.is_empty() && api_key.is_none() {
            return Err(CommandError::internal("Enter an API key."));
        }
        let mut connections = self.load()?;
        let id = connections.save(connection)?;
        if make_default {
            connections.set_default(&id);
        }
        // The key goes first. If the store of the operating system refuses it, the
        // application has no connection without a key.
        if let Some(key) = api_key {
            self.set_key(&id, &Secret::new(key))?;
        }
        self.local.save_ai_connections(&connections)?;
        self.views_of(&connections)
    }

    /// Removes a connection, its API key, and its list of models.
    pub(crate) fn delete(&self, id: &str) -> Result<Vec<AiConnectionView>, CommandError> {
        let mut connections = self.load()?;
        if connections.remove(id) {
            self.local.save_ai_connections(&connections)?;
            self.secrets.delete_entry(&key_entry(id))?;
            self.local.delete_cache(&model_cache_key(id))?;
        }
        self.views_of(&connections)
    }

    /// Stores `api_key` for the default connection. Without a connection, the
    /// application makes the first one.
    pub(crate) fn set_default_key(&self, api_key: &Secret) -> Result<(), CommandError> {
        let mut connections = self.load()?;
        let id = match connections.default_connection() {
            Some(connection) => connection.id.clone(),
            None => {
                let id = connections.save(AiConnection {
                    id: String::new(),
                    name: FIRST_AI_CONNECTION_NAME.to_owned(),
                    provider: AiProvider::Anthropic,
                    shown_models: Vec::new(),
                    default_model: None,
                    show_new_models: true,
                })?;
                self.local.save_ai_connections(&connections)?;
                id
            }
        };
        self.set_key(&id, api_key)
    }

    /// Removes the API key of the default connection. The connection stays.
    pub(crate) fn delete_default_key(&self) -> Result<(), CommandError> {
        let connections = self.load()?;
        let Some(connection) = connections.default_connection() else {
            return Ok(());
        };
        self.secrets.delete_entry(&key_entry(&connection.id))?;
        Ok(self.local.delete_cache(&model_cache_key(&connection.id))?)
    }

    fn cached_models(&self, id: &str) -> Result<Option<ModelList>, CommandError> {
        Ok(self
            .local
            .load_cache(&model_cache_key(id))?
            .and_then(|text| ModelList::from_cache_text(&text)))
    }

    /// Returns the key and the model of a new conversation: those of the default
    /// connection. `None` if no connection has a key.
    pub(crate) fn request_target(&self) -> Result<Option<RequestTarget>, CommandError> {
        let connections = self.load()?;
        let Some(connection) = connections.default_connection() else {
            return Ok(None);
        };
        let model = connection
            .default_model
            .clone()
            .unwrap_or_else(|| FALLBACK_MODEL.to_owned());
        self.target_of(&connection.id, model)
    }

    /// Returns the key and the model of a request. `choice` is the model that the
    /// user selected for the conversation. Without it, the request uses the default
    /// connection and its default model. `None` if the connection has no key.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection of `choice` does not exist.
    pub(crate) fn request_target_for(
        &self,
        choice: Option<&ModelChoice>,
    ) -> Result<Option<RequestTarget>, CommandError> {
        let Some(choice) = choice else {
            return self.request_target();
        };
        if self.load()?.get(&choice.connection_id).is_none() {
            return Err(CommandError::internal(
                "The AI connection of this conversation does not exist. Select a different model.",
            ));
        }
        self.target_of(&choice.connection_id, choice.model.clone())
    }

    /// The key of a connection, and the data of `model` from its stored list.
    fn target_of(&self, id: &str, model: String) -> Result<Option<RequestTarget>, CommandError> {
        let Some(api_key) = self.secrets.get_entry(&key_entry(id))? else {
            return Ok(None);
        };
        let info = self
            .cached_models(id)?
            .and_then(|list| list.models.into_iter().find(|item| item.id == model));
        Ok(Some(RequestTarget {
            api_key,
            model,
            info,
        }))
    }

    /// The key and the stored list of models of one connection.
    fn models_input(&self, id: &str) -> Result<(Option<Secret>, Option<ModelList>), CommandError> {
        if self.load()?.get(id).is_none() {
            return Err(CommandError::internal("The AI connection does not exist."));
        }
        Ok((
            self.secrets.get_entry(&key_entry(id))?,
            self.cached_models(id)?,
        ))
    }

    /// Stores a new list of models, and lets the connection use it.
    fn use_list(&self, id: &str, list: &ModelList) -> Result<(), CommandError> {
        self.local
            .save_cache(&model_cache_key(id), &list.to_cache_text())?;
        let mut connections = self.load()?;
        let ids: Vec<String> = list.models.iter().map(|model| model.id.clone()).collect();
        if connections.apply_models(id, &ids, &list.new_ids) {
            self.local.save_ai_connections(&connections)?;
        }
        Ok(())
    }
}

/// Returns the models of a connection. The rules of the cache are in
/// `tabloxide_assistant::load_models`.
pub(crate) async fn models_of(
    store: &AiStore,
    lister: &dyn ModelLister,
    id: &str,
    refresh: bool,
    now_secs: i64,
) -> Result<ModelsResult, CommandError> {
    let (reader, key) = (store.clone(), id.to_owned());
    let (api_key, cached) = blocking(move || reader.models_input(&key)).await?;
    let update = load_models(lister, api_key.as_ref(), cached, refresh, now_secs).await;
    if let Some(list) = update.store {
        let (writer, key) = (store.clone(), id.to_owned());
        blocking(move || writer.use_list(&key, &list)).await?;
    }
    Ok(update.result)
}

/// Makes the store of the AI connections from the state of the application.
pub(crate) fn ai_store(app: &AppHandle, state: &AppState) -> Result<AiStore, CommandError> {
    Ok(AiStore::new(
        state.local(&state_dir(app)?)?,
        state.secrets(),
    ))
}

/// Returns the AI connections. The result never has an API key.
#[tauri::command]
#[specta::specta]
pub async fn ai_connections_load(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<AiConnectionView>, CommandError> {
    let store = ai_store(&app, &state)?;
    blocking(move || store.views()).await
}

/// Adds an AI connection, or changes one. A connection with an empty identifier is
/// new, and it needs an API key. For a stored connection, `api_key` replaces the
/// stored key, and `None` keeps it.
#[tauri::command]
#[specta::specta]
pub async fn ai_connection_save(
    app: AppHandle,
    state: State<'_, AppState>,
    connection: AiConnection,
    api_key: Option<String>,
    make_default: bool,
) -> Result<Vec<AiConnectionView>, CommandError> {
    let store = ai_store(&app, &state)?;
    blocking(move || store.save(connection, api_key.as_deref(), make_default)).await
}

/// Removes an AI connection, its API key, and its list of models.
#[tauri::command]
#[specta::specta]
pub async fn ai_connection_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<AiConnectionView>, CommandError> {
    let store = ai_store(&app, &state)?;
    blocking(move || store.delete(&id)).await
}

/// Tests an API key that the application did not store yet: it asks the service
/// for the list of models. The command stores nothing.
#[tauri::command]
#[specta::specta]
pub async fn ai_connection_test(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<ModelsResult, CommandError> {
    let api_key = Secret::new(api_key.trim());
    if api_key.expose().is_empty() {
        return Err(CommandError::internal("Enter an API key."));
    }
    let lister = state.model_lister();
    let update = load_models(lister.as_ref(), Some(&api_key), None, true, now_secs()).await;
    Ok(update.result)
}

/// Returns the models that the stored API key of a connection can use.
///
/// The application keeps the last list for one day. `refresh` gets the list from
/// the service before that time. If the service does not give the list, the result
/// has the error and the last stored list.
#[tauri::command]
#[specta::specta]
pub async fn assistant_models(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: String,
    refresh: bool,
) -> Result<ModelsResult, CommandError> {
    let store = ai_store(&app, &state)?;
    let lister = state.model_lister();
    models_of(&store, lister.as_ref(), &connection_id, refresh, now_secs()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use tabloxide_assistant::{AssistantError, ModelFeatures};
    use tabloxide_workspace::{AssistantModel, MemoryStore, Preferences};

    const NOW: i64 = 1_800_000_000;

    fn store() -> (AiStore, Arc<MemoryStore>) {
        let secrets = Arc::new(MemoryStore::default());
        let local = Arc::new(LocalState::in_memory().unwrap());
        (AiStore::new(local, secrets.clone()), secrets)
    }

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

    fn model(id: &str, effort: bool) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            display_name: id.to_owned(),
            created_at: None,
            context_tokens: Some(200_000),
            max_output_tokens: Some(64_000),
            features: ModelFeatures {
                thinking: true,
                image_input: true,
                effort,
            },
        }
    }

    /// A service that gives these models, or refuses the key.
    struct FakeLister(Result<Vec<ModelInfo>, AssistantError>);

    #[async_trait]
    impl ModelLister for FakeLister {
        async fn list_models(&self, _api_key: &Secret) -> Result<Vec<ModelInfo>, AssistantError> {
            self.0.clone()
        }
    }

    #[test]
    fn a_new_application_has_no_connection_and_no_request_target() {
        let (store, _) = store();

        assert!(store.views().unwrap().is_empty());
        assert!(store.request_target().unwrap().is_none());
    }

    #[test]
    fn the_key_of_an_earlier_version_becomes_the_first_connection() {
        let (store, secrets) = store();
        secrets
            .set_entry("assistant:anthropic", &Secret::new("old-key"))
            .unwrap();
        let mut preferences = Preferences::default();
        preferences.assistant.model = AssistantModel::Haiku;
        store.local.save_preferences(preferences).unwrap();

        let views = store.views().unwrap();
        let target = store.request_target().unwrap().unwrap();

        assert_eq!(views.len(), 1);
        assert_eq!(views[0].connection.name, "Claude");
        assert!(views[0].has_key && views[0].is_default);
        assert_eq!(target.model, "claude-haiku-5-5");
        assert_eq!(target.api_key.expose(), "old-key");
    }

    #[test]
    fn a_new_connection_needs_a_key_and_the_first_one_is_the_default() {
        let (store, secrets) = store();

        let error = store
            .save(new_connection("Claude"), Some("  "), false)
            .unwrap_err();
        assert_eq!(error.message, "Enter an API key.");

        let views = store
            .save(new_connection("Claude"), Some(" key-1 "), false)
            .unwrap();

        assert_eq!(views.len(), 1);
        assert_eq!(views[0].connection.id, "ai-1");
        assert!(views[0].has_key && views[0].is_default);
        let stored = secrets.get_entry("assistant:ai-1").unwrap().unwrap();
        assert_eq!(stored.expose(), "key-1");
    }

    #[test]
    fn a_save_without_a_key_keeps_the_stored_key_and_can_change_the_default() {
        let (store, secrets) = store();
        store
            .save(new_connection("One"), Some("key-1"), false)
            .unwrap();
        let views = store
            .save(new_connection("Two"), Some("key-2"), false)
            .unwrap();
        let mut second = views[1].connection.clone();
        second.name = "Team".to_owned();

        let views = store.save(second, None, true).unwrap();

        assert_eq!(views[1].connection.name, "Team");
        assert!(views[1].is_default && !views[0].is_default);
        let stored = secrets.get_entry("assistant:ai-2").unwrap().unwrap();
        assert_eq!(stored.expose(), "key-2");
    }

    #[test]
    fn a_removal_also_removes_the_key_and_the_list_of_models() {
        let (store, secrets) = store();
        store
            .save(new_connection("One"), Some("key-1"), false)
            .unwrap();
        store
            .use_list("ai-1", &ModelList::new(vec![model("m1", true)], None, NOW))
            .unwrap();

        let views = store.delete("ai-1").unwrap();

        assert!(views.is_empty());
        assert!(secrets.get_entry("assistant:ai-1").unwrap().is_none());
        assert!(store.cached_models("ai-1").unwrap().is_none());
        assert!(store.request_target().unwrap().is_none());
    }

    #[test]
    fn the_key_field_of_the_assistant_makes_the_first_connection() {
        let (store, _) = store();

        store.set_default_key(&Secret::new("key-1")).unwrap();

        let views = store.views().unwrap();
        assert_eq!(views[0].connection.name, "Claude");
        assert!(views[0].has_key);
        let target = store.request_target().unwrap().unwrap();
        assert_eq!(target.model, FALLBACK_MODEL);
        assert!(target.info.is_none());

        store.delete_default_key().unwrap();
        assert!(store.request_target().unwrap().is_none());
        assert_eq!(store.views().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_first_list_sets_the_models_of_the_connection_and_the_request_uses_their_data() {
        let (store, _) = store();
        store
            .save(new_connection("Claude"), Some("key-1"), false)
            .unwrap();
        let lister = FakeLister(Ok(vec![model("new", false), model("old", true)]));

        let result = models_of(&store, &lister, "ai-1", false, NOW)
            .await
            .unwrap();

        assert!(matches!(
            result,
            ModelsResult::Ready {
                is_from_cache: false,
                ..
            }
        ));
        let connection = store.views().unwrap()[0].connection.clone();
        assert_eq!(connection.shown_models, vec!["new", "old"]);
        assert_eq!(connection.default_model.as_deref(), Some("new"));
        let target = store.request_target().unwrap().unwrap();
        assert_eq!(target.model, "new");
        assert!(!target.info.unwrap().features.effort);
    }

    #[tokio::test]
    async fn a_conversation_can_use_a_model_of_a_different_connection() {
        let (store, _) = store();
        store
            .save(new_connection("One"), Some("key-1"), false)
            .unwrap();
        store
            .save(new_connection("Two"), Some("key-2"), false)
            .unwrap();
        let lister = FakeLister(Ok(vec![model("new", true), model("old", false)]));
        models_of(&store, &lister, "ai-2", false, NOW)
            .await
            .unwrap();
        let choice = |connection_id: &str| ModelChoice {
            connection_id: connection_id.to_owned(),
            model: "old".to_owned(),
        };

        let target = store
            .request_target_for(Some(&choice("ai-2")))
            .unwrap()
            .unwrap();
        let unknown = store.request_target_for(Some(&choice("ai-9"))).unwrap_err();
        let default = store.request_target_for(None).unwrap().unwrap();

        assert_eq!(target.api_key.expose(), "key-2");
        assert_eq!(target.model, "old");
        assert!(!target.info.unwrap().features.effort);
        assert!(unknown.message.contains("does not exist"));
        assert_eq!(default.api_key.expose(), "key-1");
    }

    #[tokio::test]
    async fn a_new_key_removes_the_stored_list_of_models() {
        let (store, _) = store();
        let views = store
            .save(new_connection("Claude"), Some("key-1"), false)
            .unwrap();
        let lister = FakeLister(Ok(vec![model("m1", true)]));
        models_of(&store, &lister, "ai-1", false, NOW)
            .await
            .unwrap();

        store
            .save(views[0].connection.clone(), Some("key-2"), false)
            .unwrap();

        assert!(store.cached_models("ai-1").unwrap().is_none());
    }

    #[tokio::test]
    async fn a_key_that_the_service_refuses_gives_a_failed_result() {
        let (store, _) = store();
        store
            .save(new_connection("Claude"), Some("bad"), false)
            .unwrap();
        let lister = FakeLister(Err(AssistantError::missing_key()));

        let result = models_of(&store, &lister, "ai-1", true, NOW).await.unwrap();

        assert!(matches!(result, ModelsResult::Failed { cached: None, .. }));
        assert!(store.views().unwrap()[0].connection.default_model.is_none());
    }

    #[tokio::test]
    async fn the_models_of_an_unknown_connection_are_an_error() {
        let (store, _) = store();
        let lister = FakeLister(Ok(Vec::new()));

        let error = models_of(&store, &lister, "ai-9", false, NOW)
            .await
            .unwrap_err();

        assert_eq!(error.message, "The AI connection does not exist.");
    }
}
