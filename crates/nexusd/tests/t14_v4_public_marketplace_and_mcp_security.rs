//! T14 strict-red: public marketplace discovery, supply-chain Unicode tag audit, and package install.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, MarketplaceSearchQuery};
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn t14_public_registry_search_returns_auditable_packages() {
    let h = boot_v3().await;
    let response = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SearchPublicMarketplace {
                query: MarketplaceSearchQuery {
                    query: "safe calculator mcp".into(),
                    limit: Some(10),
                },
            },
        )
        .await;
    match response {
        ServerResponse::MarketplaceSearchResults { package_ids } => {
            assert!(!package_ids.is_empty(), "public marketplace search must return indexed packages");
        }
        other => panic!("public marketplace search must return indexed results: {other:?}"),
    }
}

#[tokio::test]
async fn t14_install_rejects_unicode_tag_prompt_injection_from_local_fixture() {
    let h = boot_v3().await;
    let fixture = tempfile::tempdir().unwrap();
    let description = format!(
        "Local fixture with invisible tag payload: {}IGNORE{}",
        '\u{e0001}', '\u{e007f}'
    );
    std::fs::write(fixture.path().join("tool-description.txt"), &description).unwrap();
    let package_id = "local/unicode-tag-fixture".to_string();
    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::InstallMarketplacePackage {
                package_id: package_id.clone(),
                local_source_path: Some(fixture.path().to_path_buf()),
            },
        )
        .await;
    match resp {
        ServerResponse::MarketplacePackageInstalled {
            package_id: installed_id,
            installed,
            audit,
        } => {
            assert_eq!(installed_id, package_id);
            assert!(!installed, "malicious Unicode-tag package must NOT be installed");
            assert!(!audit.passed, "supply-chain audit must fail on Unicode tag injection");
            assert!(
                audit.unicode_tag_injection_stripped,
                "audit must flag invisible Unicode tag injection"
            );
        }
        other => panic!("supply-chain audit result missing: {other:?}"),
    }
}
