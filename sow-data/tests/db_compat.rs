//! Expand/contract DB schema compatibility tests.
//!
//! Verifies that persisted Redb records serialized by prior and current schemas
//! still deserialize cleanly without requiring a destructive migration.

use sow_data::DB_SCHEMA_VERSION;
#[cfg(feature = "server")]
use sow_data::db::{PlayerAccount, PlayerProfile};
use sow_data::profile::{PublicProfileIndex, SeasonRating, SeasonRecord};

#[test]
fn db_schema_version_is_positive() {
    assert!(DB_SCHEMA_VERSION >= 1);
}

#[cfg(feature = "server")]
#[test]
fn deserialize_prior_and_current_player_account_fixtures() {
    // Prior schema fixture: omits defaulted fields (kind, auth_secret_hash, newer profile fields).
    let profile_json = serde_json::to_string(&PlayerProfile::default()).unwrap();
    let prior_json = format!(
        r#"{{
            "account_id": "acc_prior_001",
            "display_name": "PriorCommander",
            "profile": {profile_json},
            "linked_identities": [],
            "created_at": 1700000000,
            "updated_at": 1700000000
        }}"#
    );
    let prior: PlayerAccount = serde_json::from_str(&prior_json)
        .expect("prior PlayerAccount fixture must deserialize");
    assert_eq!(prior.id, "acc_prior_001");
    assert_eq!(prior.display_name, "PriorCommander");
    assert!(prior.auth_secret_hash.is_none());

    // Round-trip current schema serialization.
    let roundtrip_bytes = serde_json::to_vec(&prior).expect("serialize current PlayerAccount");
    let current: PlayerAccount = serde_json::from_slice(&roundtrip_bytes)
        .expect("round-trip current PlayerAccount must deserialize");
    assert_eq!(current.id, prior.id);
    assert_eq!(current.display_name, prior.display_name);
}

#[test]
fn deserialize_prior_and_current_season_rating_fixtures() {
    // Prior v2 fixture (without newer optional/default fields).
    let prior_v2 = r#"{
        "schema_version": 2,
        "account_id": "acc_legacy_rating",
        "season_id": 1,
        "queue": "Ranked1v1",
        "mode": "FFA",
        "games_played": 4,
        "wins": 2,
        "mu": 1000.0,
        "sigma": 100.0,
        "score": 1000,
        "tier": "Bronze",
        "division": "II",
        "peak_score": 1000,
        "placements_complete": false,
        "updated_at": 1700000001
    }"#;
    let mut rating: SeasonRating = serde_json::from_str(prior_v2)
        .expect("prior SeasonRating fixture must deserialize");
    rating.normalize_ladder();
    assert_eq!(rating.account_id, "acc_legacy_rating");
    assert_eq!(rating.games_played, 4);

    // Current round-trip
    let encoded = serde_json::to_vec(&rating).expect("serialize current SeasonRating");
    let decoded: SeasonRating = serde_json::from_slice(&encoded)
        .expect("round-trip current SeasonRating must deserialize");
    assert_eq!(decoded.account_id, "acc_legacy_rating");
    assert_eq!(decoded.wins, 2);
}

#[test]
fn deserialize_prior_and_current_season_and_public_index_fixtures() {
    let season_json = r#"{
        "id": 1,
        "name": "Season 1",
        "status": "active",
        "starts_at": 1700000000,
        "ends_at": null
    }"#;
    let season: SeasonRecord =
        serde_json::from_str(season_json).expect("SeasonRecord fixture must deserialize");
    assert_eq!(season.id, 1);
    let rt_season: SeasonRecord =
        serde_json::from_slice(&serde_json::to_vec(&season).unwrap()).unwrap();
    assert_eq!(rt_season.name, "Season 1");

    // Prior PublicProfileIndex fixture: omits defaulted verified_wins / level fields.
    let prior_idx = r#"{
        "account_id": "acc_idx_001",
        "display_name": "IndexPlayer",
        "kind": "Human",
        "updated_at": 1700000123
    }"#;
    let idx: PublicProfileIndex = serde_json::from_str(prior_idx)
        .expect("prior PublicProfileIndex fixture must deserialize");
    assert_eq!(idx.account_id, "acc_idx_001");
    assert_eq!(idx.verified_wins, 0);
    assert_eq!(idx.level, 0);
    let rt_idx: PublicProfileIndex =
        serde_json::from_slice(&serde_json::to_vec(&idx).unwrap()).unwrap();
    assert_eq!(rt_idx, idx);
}

