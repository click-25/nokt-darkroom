//! Capability cache keyed by configuration identity and revision.

use std::collections::HashMap;

use crate::config::{AiModelCapabilities, AiProfile, AiProtocol, AzureStyle};

/// Cache key covering profile ID, normalized endpoint, protocol, route version, model/deployment,
/// and configuration revision. Any address, model, auth, or route change produces a new key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CapabilityKey {
    pub profile_id: String,
    pub endpoint: String,
    pub protocol: AiProtocol,
    pub route_version: String,
    pub model_id: String,
    pub revision: u64,
}

impl CapabilityKey {
    #[must_use]
    pub fn new(profile: &AiProfile, model_id: &str, normalized_endpoint: &str) -> Self {
        let route_version = match profile.protocol {
            AiProtocol::AzureOpenAi => format!(
                "{:?}:{}",
                profile.route.azure_style, profile.route.api_version
            ),
            AiProtocol::VertexAiGemini => format!(
                "{}:{}:{}",
                profile.route.vertex_project,
                profile.route.vertex_region,
                profile.route.vertex_publisher
            ),
            _ => String::new(),
        };
        let auth_tag = format!("{:?}", profile.auth);
        let endpoint = format!("{normalized_endpoint}|{auth_tag}");
        let _ = AzureStyle::V1Chat;
        Self {
            profile_id: profile.id.clone(),
            endpoint,
            protocol: profile.protocol,
            route_version,
            model_id: model_id.to_owned(),
            revision: profile.revision,
        }
    }
}

/// In-memory capability cache (never persisted; safe to drop on shutdown).
#[derive(Debug, Default)]
pub struct CapabilityCache {
    entries: HashMap<CapabilityKey, AiModelCapabilities>,
}

impl CapabilityCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn get(&self, key: &CapabilityKey) -> Option<&AiModelCapabilities> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: CapabilityKey, capabilities: AiModelCapabilities) {
        self.entries.insert(key, capabilities);
    }

    pub fn invalidate_profile(&mut self, profile_id: &str) {
        self.entries.retain(|key, _| key.profile_id != profile_id);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Merges verified states from a successful capability test into the cached record.
    pub fn record_verified(
        &mut self,
        key: &CapabilityKey,
        fallback: &AiModelCapabilities,
        update: impl FnOnce(&mut AiModelCapabilities),
    ) {
        let mut capabilities = self
            .entries
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.clone());
        update(&mut capabilities);
        self.entries.insert(key.clone(), capabilities);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AiAuthKind, AiProtocol, AiRouteOptions};

    fn profile() -> AiProfile {
        AiProfile {
            id: "p1".into(),
            protocol: AiProtocol::AzureOpenAi,
            base_url: "https://res.openai.azure.com/openai/v1".into(),
            auth: AiAuthKind::ApiKey,
            route: AiRouteOptions {
                api_version: "2024-10-21".into(),
                ..AiRouteOptions::default()
            },
            revision: 1,
            ..AiProfile::default()
        }
    }

    #[test]
    fn cache_key_changes_with_endpoint_model_route_and_revision() {
        let p = profile();
        let base = CapabilityKey::new(&p, "dep", "https://res.openai.azure.com/openai/v1");
        let model = CapabilityKey::new(&p, "dep2", "https://res.openai.azure.com/openai/v1");
        let endpoint = CapabilityKey::new(&p, "dep", "https://other.openai.azure.com/openai/v1");
        let mut p2 = p.clone();
        p2.route.api_version = "2025-01-01".into();
        let route = CapabilityKey::new(&p2, "dep", "https://res.openai.azure.com/openai/v1");
        let mut p3 = p.clone();
        p3.revision = 2;
        let revision = CapabilityKey::new(&p3, "dep", "https://res.openai.azure.com/openai/v1");
        assert_ne!(base, model);
        assert_ne!(base, endpoint);
        assert_ne!(base, route);
        assert_ne!(base, revision);
    }
}
