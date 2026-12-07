use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::ModelOptionSchema;
use crate::cli::ModelsCommand;
use crate::transport::{NexusClient, TransportError};

pub async fn execute_models_command(client: &NexusClient, command: &ModelsCommand, global_json: bool) -> Result<(), TransportError> {
    match command {
        ModelsCommand::List { refresh, json } => {
            let response = client.request(ClientRequest::ListAvailableModels { force_refresh: *refresh }).await?;
            let ServerResponse::AvailableModels { items, source, gateway_url, etag, fetched_at_ms } = response else {
                return Err(TransportError::UnexpectedResponse("models catalog unavailable".into()));
            };
            if *json || global_json {
                println!("{}", serde_json::to_string(&serde_json::json!({"ok": true, "source": source, "gateway_url": gateway_url, "etag": etag, "count": items.len(), "models": items})).unwrap_or_default());
            } else {
                println!("Magpie models · source={} · fetched_at_ms={}", source, fetched_at_ms);
                let mut grouped = std::collections::BTreeMap::<String, Vec<ModelOptionSchema>>::new();
                for item in items { grouped.entry(item.owned_by.clone().unwrap_or_else(|| item.provider.clone())).or_default().push(item); }
                for (owner, mut models) in grouped { models.sort_by(|a,b| a.model_id.cmp(&b.model_id)); println!("\n[{owner}]"); for model in models { println!("  {:<42} {:<28} {:>7} ctx  out {:>7}  reason={}  {}", model.model_id, model.display_name.unwrap_or_default(), compact(model.context_window), compact(model.max_output_tokens), if model.reasoning_efforts.is_empty() { "-".into() } else { model.reasoning_efforts.join(",") }, model.catalog_source.unwrap_or_else(|| source.clone())); } }
            }
        }
    }
    Ok(())
}

fn compact(tokens: u64) -> String {
    if tokens >= 1_000_000 { format!("{}M", tokens / 1_000_000) } else if tokens >= 1_000 { format!("{}K", tokens / 1_000) } else { tokens.to_string() }
}
