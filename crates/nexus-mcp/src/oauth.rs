//! OAuth 2.1 PKCE (`S256`) + RFC 9728 Protected Resource Metadata + RFC 8414 Authorization Server
//! Metadata + RFC 7591 Dynamic Client Registration state machine for external MCP servers.

use crate::error::{McpError, constant_time_eq};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;
use url::{Host, Url, form_urlencoded};

/// RFC 9728 Protected Resource Metadata document (`/.well-known/oauth-protected-resource`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProtectedResourceMetadata {
    pub resource: String,
    #[serde(default)]
    pub authorization_servers: Vec<String>,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub bearer_methods_supported: Vec<String>,
    #[serde(default)]
    pub resource_documentation: Option<String>,
}

/// RFC 8414 Authorization Server Metadata document (`/.well-known/oauth-authorization-server`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthorizationServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub registration_endpoint: Option<String>,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub response_types_supported: Vec<String>,
    #[serde(default)]
    pub grant_types_supported: Vec<String>,
    #[serde(default)]
    pub code_challenge_methods_supported: Vec<String>,
}

/// RFC 7591 Dynamic Client Registration request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicClientRegistrationRequest {
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub token_endpoint_auth_method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl DynamicClientRegistrationRequest {
    pub fn public_pkce_client(client_name: impl Into<String>, redirect_uri: impl Into<String>) -> Self {
        Self {
            client_name: client_name.into(),
            redirect_uris: vec![redirect_uri.into()],
            grant_types: vec![
                "authorization_code".to_string(),
                "refresh_token".to_string(),
            ],
            response_types: vec!["code".to_string()],
            token_endpoint_auth_method: "none".to_string(),
            scope: None,
        }
    }
}

/// RFC 7591 Dynamic Client Registration response payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicClientRegistrationResponse {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub client_id_issued_at: Option<i64>,
    #[serde(default)]
    pub client_secret_expires_at: Option<i64>,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub token_endpoint_auth_method: Option<String>,
}

/// OAuth 2.1 PKCE (`S256`) verifier/challenge pair per RFC 7636.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkcePair {
    pub code_verifier: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
}

impl PkcePair {
    pub fn generate() -> Self {
        let mut random_bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut random_bytes);
        let verifier = URL_SAFE_NO_PAD.encode(random_bytes);
        Self::from_verifier(verifier).expect("32 random bytes base64url is valid 43-char verifier")
    }

    pub fn from_verifier(code_verifier: impl Into<String>) -> Result<Self, McpError> {
        let verifier = code_verifier.into();
        let len = verifier.len();
        if !(43..=128).contains(&len) {
            return Err(McpError::OAuthError(format!(
                "PKCE code_verifier length {len} must be within 43..=128 characters"
            )));
        }
        if !verifier.bytes().all(is_pkce_unreserved_char) {
            return Err(McpError::OAuthError(
                "PKCE code_verifier contains characters outside RFC 7636 unreserved set [A-Za-z0-9-._~]"
                    .to_string(),
            ));
        }
        let code_challenge = compute_s256_code_challenge(&verifier);
        Ok(Self {
            code_verifier: verifier,
            code_challenge,
            code_challenge_method: "S256".to_string(),
        })
    }
}

fn is_pkce_unreserved_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Computes `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` without `=` padding per RFC 7636 §4.2.
pub fn compute_s256_code_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub fn generate_csrf_state() -> String {
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn verify_csrf_state(expected: &str, received: &str) -> Result<(), McpError> {
    if expected.is_empty() || !constant_time_eq(expected.as_bytes(), received.as_bytes()) {
        return Err(McpError::OAuthError(
            "OAuth 2.1 CSRF state parameter mismatch".to_string(),
        ));
    }
    Ok(())
}

static WWW_AUTH_RESOURCE_META_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bresource_metadata\s*=\s*(?:"([^"]+)"|([^\s,;]+))"#)
        .expect("valid WWW-Authenticate resource_metadata regex")
});

/// Parses `WWW-Authenticate: Bearer ... resource_metadata="https://..."` per RFC 9728 §5.1.
pub fn parse_www_authenticate_resource_metadata(header_value: &str) -> Option<Url> {
    if !header_value.trim_start().to_ascii_lowercase().starts_with("bearer") {
        return None;
    }
    let caps = WWW_AUTH_RESOURCE_META_RE.captures(header_value)?;
    let raw = caps
        .get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str())?;
    Url::parse(raw).ok()
}

/// Builds the RFC 9728 well-known Protected Resource Metadata URL for a target MCP resource URL.
pub fn well_known_protected_resource_url(resource_url: &Url) -> Result<Url, McpError> {
    let mut base = resource_url.clone();
    let suffix_path = match resource_url.path() {
        "" | "/" => String::new(),
        other => other.to_string(),
    };
    base.set_query(None);
    base.set_fragment(None);
    base.set_path(&format!("/.well-known/oauth-protected-resource{suffix_path}"));
    Ok(base)
}

/// Builds the RFC 8414 well-known Authorization Server Metadata URL for an issuer URL.
pub fn well_known_authorization_server_url(issuer_url: &Url) -> Result<Url, McpError> {
    let mut base = issuer_url.clone();
    let suffix_path = match issuer_url.path().trim_end_matches('/') {
        "" => String::new(),
        other => other.to_string(),
    };
    base.set_query(None);
    base.set_fragment(None);
    base.set_path(&format!("/.well-known/oauth-authorization-server{suffix_path}"));
    Ok(base)
}

/// Validates that an OAuth 2.1 metadata, registration, or token endpoint URL uses `https://`
/// or loopback `http://` (`127.0.0.1`, `localhost`, `[::1]`) with no embedded userinfo credentials.
pub fn validate_oauth_endpoint_url(url: &Url, context: &str) -> Result<(), McpError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(McpError::OAuthError(format!(
            "{context} URL must not contain embedded userinfo credentials"
        )));
    }

    match url.scheme() {
        "https" => match url.host() {
            Some(Host::Ipv4(ip)) if ip.octets()[0] == 169 && ip.octets()[1] == 254 => {
                Err(McpError::OAuthError(format!(
                    "{context} URL blocked link-local metadata address '{ip}'"
                )))
            }
            Some(_) => Ok(()),
            None => Err(McpError::OAuthError(format!(
                "{context} HTTPS URL is missing a valid host"
            ))),
        },
        "http" => {
            let is_loopback = match url.host() {
                Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
                Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
                Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                None => false,
            };
            if is_loopback {
                Ok(())
            } else {
                Err(McpError::OAuthError(format!(
                    "{context} plain HTTP URL '{url}' rejected: only https:// or loopback http://127.0.0.1, localhost, or [::1] are permitted"
                )))
            }
        }
        other => Err(McpError::OAuthError(format!(
            "{context} URL scheme '{other}' rejected: must be https:// or loopback http://"
        ))),
    }
}

pub async fn fetch_protected_resource_metadata(
    client: &reqwest::Client,
    metadata_url: &Url,
) -> Result<ProtectedResourceMetadata, McpError> {
    validate_oauth_endpoint_url(metadata_url, "RFC 9728 resource_metadata")?;
    let resp = client
        .get(metadata_url.clone())
        .send()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 9728 fetch failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(McpError::OAuthError(format!(
            "RFC 9728 metadata endpoint returned HTTP {}",
            resp.status()
        )));
    }
    resp.json::<ProtectedResourceMetadata>()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 9728 invalid JSON: {e}")))
}

pub async fn fetch_authorization_server_metadata(
    client: &reqwest::Client,
    issuer_url: &Url,
) -> Result<AuthorizationServerMetadata, McpError> {
    validate_oauth_endpoint_url(issuer_url, "RFC 8414 issuer")?;
    let metadata_url = well_known_authorization_server_url(issuer_url)?;
    let resp = client
        .get(metadata_url)
        .send()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 8414 fetch failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(McpError::OAuthError(format!(
            "RFC 8414 metadata endpoint returned HTTP {}",
            resp.status()
        )));
    }
    let meta = resp
        .json::<AuthorizationServerMetadata>()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 8414 invalid JSON: {e}")))?;
    if !meta.code_challenge_methods_supported.is_empty()
        && !meta
            .code_challenge_methods_supported
            .iter()
            .any(|m| m == "S256")
    {
        return Err(McpError::OAuthError(
            "authorization server does not support OAuth 2.1 mandatory S256 PKCE".to_string(),
        ));
    }
    Ok(meta)
}

pub async fn register_dynamic_client(
    client: &reqwest::Client,
    registration_endpoint: &Url,
    request: &DynamicClientRegistrationRequest,
) -> Result<DynamicClientRegistrationResponse, McpError> {
    validate_oauth_endpoint_url(registration_endpoint, "RFC 7591 registration_endpoint")?;
    let resp = client
        .post(registration_endpoint.clone())
        .json(request)
        .send()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 7591 registration failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(McpError::OAuthError(format!(
            "RFC 7591 registration endpoint returned HTTP {}",
            resp.status()
        )));
    }
    resp.json::<DynamicClientRegistrationResponse>()
        .await
        .map_err(|e| McpError::OAuthError(format!("RFC 7591 invalid response JSON: {e}")))
}

pub struct AuthorizationUrlParams<'a> {
    pub authorization_endpoint: &'a str,
    pub client_id: &'a str,
    pub redirect_uri: &'a str,
    pub state: &'a str,
    pub pkce: &'a PkcePair,
    pub scope: Option<&'a str>,
    pub resource: Option<&'a str>,
}

pub fn build_authorization_url(params: &AuthorizationUrlParams<'_>) -> Result<Url, McpError> {
    let mut url = Url::parse(params.authorization_endpoint)
        .map_err(|e| McpError::OAuthError(format!("invalid authorization_endpoint: {e}")))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("response_type", "code");
        qp.append_pair("client_id", params.client_id);
        qp.append_pair("redirect_uri", params.redirect_uri);
        qp.append_pair("state", params.state);
        qp.append_pair("code_challenge", &params.pkce.code_challenge);
        qp.append_pair("code_challenge_method", &params.pkce.code_challenge_method);
        if let Some(scope) = params.scope
            && !scope.is_empty()
        {
            qp.append_pair("scope", scope);
        }
        if let Some(resource) = params.resource
            && !resource.is_empty()
        {
            qp.append_pair("resource", resource);
        }
    }
    Ok(url)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OAuthTokenResponse {
    pub access_token: String,
    pub token_type: String,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

impl fmt::Debug for OAuthTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokenResponse")
            .field("access_token", &"<REDACTED>")
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<REDACTED>"),
            )
            .field("scope", &self.scope)
            .finish()
    }
}

pub async fn exchange_authorization_code(
    client: &reqwest::Client,
    token_endpoint: &Url,
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    code_verifier: &str,
    resource: Option<&str>,
) -> Result<OAuthTokenResponse, McpError> {
    validate_oauth_endpoint_url(token_endpoint, "OAuth 2.1 token_endpoint")?;
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("client_id", client_id)
        .append_pair("code_verifier", code_verifier);
    if let Some(res) = resource
        && !res.is_empty()
    {
        form.append_pair("resource", res);
    }
    let encoded_body = form.finish();

    let resp = client
        .post(token_endpoint.clone())
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(encoded_body)
        .send()
        .await
        .map_err(|e| McpError::OAuthError(format!("token exchange HTTP error: {e}")))?;
    if !resp.status().is_success() {
        return Err(McpError::OAuthError(format!(
            "token exchange failed with HTTP {}",
            resp.status()
        )));
    }
    resp.json::<OAuthTokenResponse>()
        .await
        .map_err(|e| McpError::OAuthError(format!("invalid token response JSON: {e}")))
}

pub async fn refresh_access_token(
    client: &reqwest::Client,
    token_endpoint: &Url,
    client_id: &str,
    refresh_token: &str,
    resource: Option<&str>,
) -> Result<OAuthTokenResponse, McpError> {
    validate_oauth_endpoint_url(token_endpoint, "OAuth 2.1 token_endpoint")?;
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "refresh_token")
        .append_pair("refresh_token", refresh_token)
        .append_pair("client_id", client_id);
    if let Some(res) = resource
        && !res.is_empty()
    {
        form.append_pair("resource", res);
    }
    let encoded_body = form.finish();

    let resp = client
        .post(token_endpoint.clone())
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(encoded_body)
        .send()
        .await
        .map_err(|e| McpError::OAuthError(format!("token refresh HTTP error: {e}")))?;
    if !resp.status().is_success() {
        return Err(McpError::OAuthError(format!(
            "token refresh failed with HTTP {}",
            resp.status()
        )));
    }
    resp.json::<OAuthTokenResponse>()
        .await
        .map_err(|e| McpError::OAuthError(format!("invalid refresh response JSON: {e}")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthFlowState {
    Unauthenticated,
    ResourceDiscovered {
        resource_meta: ProtectedResourceMetadata,
    },
    ServerDiscovered {
        resource_meta: ProtectedResourceMetadata,
        auth_meta: AuthorizationServerMetadata,
    },
    ClientRegistered {
        resource_meta: ProtectedResourceMetadata,
        auth_meta: AuthorizationServerMetadata,
        registration: DynamicClientRegistrationResponse,
    },
    AwaitingUserCallback {
        resource_meta: ProtectedResourceMetadata,
        auth_meta: AuthorizationServerMetadata,
        client_id: String,
        redirect_uri: String,
        csrf_state: String,
        pkce: PkcePair,
        authorization_url: String,
    },
    Authorized {
        resource: String,
        auth_meta: AuthorizationServerMetadata,
        client_id: String,
        tokens: OAuthTokenResponse,
    },
}

/// Stateful OAuth 2.1 PKCE session machine orchestrating RFC 9728 -> RFC 8414 -> RFC 7591 ->
/// S256 PKCE authorization -> code exchange -> refresh rotation.
pub struct OAuthPkceStateMachine {
    http: reqwest::Client,
    state: OAuthFlowState,
}

impl Default for OAuthPkceStateMachine {
    fn default() -> Self {
        Self::new(reqwest::Client::new())
    }
}

impl OAuthPkceStateMachine {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            state: OAuthFlowState::Unauthenticated,
        }
    }

    pub fn state(&self) -> &OAuthFlowState {
        &self.state
    }

    pub async fn discover_from_www_authenticate(
        &mut self,
        www_authenticate: &str,
        fallback_resource_url: &Url,
    ) -> Result<&ProtectedResourceMetadata, McpError> {
        let meta_url = match parse_www_authenticate_resource_metadata(www_authenticate) {
            Some(url) => url,
            None => well_known_protected_resource_url(fallback_resource_url)?,
        };
        validate_oauth_endpoint_url(&meta_url, "WWW-Authenticate resource_metadata")?;
        let resource_meta = fetch_protected_resource_metadata(&self.http, &meta_url).await?;
        self.state = OAuthFlowState::ResourceDiscovered { resource_meta };
        match &self.state {
            OAuthFlowState::ResourceDiscovered { resource_meta } => Ok(resource_meta),
            _ => unreachable!(),
        }
    }

    pub async fn discover_authorization_server(
        &mut self,
    ) -> Result<&AuthorizationServerMetadata, McpError> {
        let resource_meta = match &self.state {
            OAuthFlowState::ResourceDiscovered { resource_meta } => resource_meta.clone(),
            _ => {
                return Err(McpError::OAuthError(
                    "must complete RFC 9728 resource discovery before RFC 8414 server discovery"
                        .to_string(),
                ));
            }
        };
        let issuer_str = resource_meta
            .authorization_servers
            .first()
            .ok_or_else(|| {
                McpError::OAuthError(
                    "ProtectedResourceMetadata lists zero authorization_servers".to_string(),
                )
            })?;
        let issuer_url = Url::parse(issuer_str)
            .map_err(|e| McpError::OAuthError(format!("invalid issuer URL '{issuer_str}': {e}")))?;
        let auth_meta = fetch_authorization_server_metadata(&self.http, &issuer_url).await?;
        self.state = OAuthFlowState::ServerDiscovered {
            resource_meta,
            auth_meta,
        };
        match &self.state {
            OAuthFlowState::ServerDiscovered { auth_meta, .. } => Ok(auth_meta),
            _ => unreachable!(),
        }
    }

    pub async fn register_client(
        &mut self,
        client_name: &str,
        redirect_uri: &str,
    ) -> Result<&DynamicClientRegistrationResponse, McpError> {
        let (resource_meta, auth_meta) = match &self.state {
            OAuthFlowState::ServerDiscovered {
                resource_meta,
                auth_meta,
            } => (resource_meta.clone(), auth_meta.clone()),
            _ => {
                return Err(McpError::OAuthError(
                    "must discover authorization server before RFC 7591 dynamic registration"
                        .to_string(),
                ));
            }
        };
        let reg_endpoint_str = auth_meta.registration_endpoint.as_deref().ok_or_else(|| {
            McpError::OAuthError("authorization server has no registration_endpoint".to_string())
        })?;
        let reg_url = Url::parse(reg_endpoint_str)
            .map_err(|e| McpError::OAuthError(format!("invalid registration_endpoint: {e}")))?;
        let req = DynamicClientRegistrationRequest::public_pkce_client(client_name, redirect_uri);
        let registration = register_dynamic_client(&self.http, &reg_url, &req).await?;
        self.state = OAuthFlowState::ClientRegistered {
            resource_meta,
            auth_meta,
            registration,
        };
        match &self.state {
            OAuthFlowState::ClientRegistered { registration, .. } => Ok(registration),
            _ => unreachable!(),
        }
    }

    pub fn begin_authorization(&mut self, scope: Option<&str>) -> Result<Url, McpError> {
        let (resource_meta, auth_meta, registration) = match &self.state {
            OAuthFlowState::ClientRegistered {
                resource_meta,
                auth_meta,
                registration,
            } => (resource_meta.clone(), auth_meta.clone(), registration.clone()),
            _ => {
                return Err(McpError::OAuthError(
                    "must register client before starting PKCE authorization".to_string(),
                ));
            }
        };
        let redirect_uri = registration
            .redirect_uris
            .first()
            .cloned()
            .ok_or_else(|| McpError::OAuthError("missing registered redirect_uri".to_string()))?;
        let pkce = PkcePair::generate();
        let csrf_state = generate_csrf_state();
        let auth_url = build_authorization_url(&AuthorizationUrlParams {
            authorization_endpoint: &auth_meta.authorization_endpoint,
            client_id: &registration.client_id,
            redirect_uri: &redirect_uri,
            state: &csrf_state,
            pkce: &pkce,
            scope,
            resource: Some(&resource_meta.resource),
        })?;

        self.state = OAuthFlowState::AwaitingUserCallback {
            resource_meta,
            auth_meta,
            client_id: registration.client_id,
            redirect_uri,
            csrf_state,
            pkce,
            authorization_url: auth_url.to_string(),
        };
        Ok(auth_url)
    }

    pub async fn complete_callback(
        &mut self,
        received_code: &str,
        received_state: &str,
    ) -> Result<&OAuthTokenResponse, McpError> {
        let (resource_meta, auth_meta, client_id, redirect_uri, csrf_state, pkce) = match &self.state
        {
            OAuthFlowState::AwaitingUserCallback {
                resource_meta,
                auth_meta,
                client_id,
                redirect_uri,
                csrf_state,
                pkce,
                ..
            } => (
                resource_meta.clone(),
                auth_meta.clone(),
                client_id.clone(),
                redirect_uri.clone(),
                csrf_state.clone(),
                pkce.clone(),
            ),
            _ => {
                return Err(McpError::OAuthError(
                    "state machine is not awaiting an OAuth callback".to_string(),
                ));
            }
        };

        verify_csrf_state(&csrf_state, received_state)?;
        let token_url = Url::parse(&auth_meta.token_endpoint)
            .map_err(|e| McpError::OAuthError(format!("invalid token_endpoint: {e}")))?;
        let tokens = exchange_authorization_code(
            &self.http,
            &token_url,
            &client_id,
            &redirect_uri,
            received_code,
            &pkce.code_verifier,
            Some(&resource_meta.resource),
        )
        .await?;

        self.state = OAuthFlowState::Authorized {
            resource: resource_meta.resource,
            auth_meta,
            client_id,
            tokens,
        };
        match &self.state {
            OAuthFlowState::Authorized { tokens, .. } => Ok(tokens),
            _ => unreachable!(),
        }
    }

    pub async fn refresh(&mut self) -> Result<&OAuthTokenResponse, McpError> {
        let (resource, auth_meta, client_id, refresh_tok) = match &self.state {
            OAuthFlowState::Authorized {
                resource,
                auth_meta,
                client_id,
                tokens,
            } => {
                let rt = tokens.refresh_token.clone().ok_or_else(|| {
                    McpError::OAuthError("no refresh_token present in active token set".to_string())
                })?;
                (resource.clone(), auth_meta.clone(), client_id.clone(), rt)
            }
            _ => {
                return Err(McpError::OAuthError(
                    "cannot refresh before reaching Authorized state".to_string(),
                ));
            }
        };
        let token_url = Url::parse(&auth_meta.token_endpoint)
            .map_err(|e| McpError::OAuthError(format!("invalid token_endpoint: {e}")))?;
        let new_tokens = refresh_access_token(
            &self.http,
            &token_url,
            &client_id,
            &refresh_tok,
            Some(&resource),
        )
        .await?;
        self.state = OAuthFlowState::Authorized {
            resource,
            auth_meta,
            client_id,
            tokens: new_tokens,
        };
        match &self.state {
            OAuthFlowState::Authorized { tokens, .. } => Ok(tokens),
            _ => unreachable!(),
        }
    }
}
