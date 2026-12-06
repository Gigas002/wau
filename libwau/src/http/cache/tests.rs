use std::{sync::Arc, time::Duration};

use crate::{
    clock::ManualClock,
    http::{CacheTtl, HttpResponse, cache::Cache},
};

/// A cache in `dir` on a clock at an arbitrary time, which the test moves.
fn cache_at(dir: &std::path::Path) -> (Cache, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::at(Duration::from_secs(1_700_000_000)));
    (Cache::new(dir, clock.clone()), clock)
}

fn sample_response(body: &str) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
        body: body.as_bytes().to_vec(),
    }
}

#[tokio::test]
async fn cache_miss_on_unknown_key() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = cache_at(dir.path());
    assert!(cache.get("missing").await.is_none());
}

#[tokio::test]
async fn cache_put_then_get_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = cache_at(dir.path());
    let response = sample_response("hello");
    cache.put("key", &response, CacheTtl::Indefinite).await;

    let hit = cache.get("key").await.unwrap();
    assert_eq!(hit, response);
}

#[tokio::test]
async fn cache_never_does_not_store() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = cache_at(dir.path());
    cache
        .put("key", &sample_response("hello"), CacheTtl::Never)
        .await;
    assert!(cache.get("key").await.is_none());
}

#[tokio::test]
async fn cache_entry_is_fresh_until_its_ttl_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, clock) = cache_at(dir.path());
    let ttl = CacheTtl::For(Duration::from_secs(60));
    cache.put("key", &sample_response("hello"), ttl).await;

    clock.advance(Duration::from_millis(59_999));
    assert!(cache.get("key").await.is_some());
    clock.advance(Duration::from_millis(1));
    assert!(cache.get("key").await.is_none());
}

#[tokio::test]
async fn a_zero_ttl_entry_is_stale_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = cache_at(dir.path());
    let ttl = CacheTtl::For(Duration::ZERO);
    cache.put("key", &sample_response("hello"), ttl).await;
    assert!(cache.get("key").await.is_none());
}

#[tokio::test]
async fn an_indefinite_entry_never_expires() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, clock) = cache_at(dir.path());
    cache
        .put("key", &sample_response("hello"), CacheTtl::Indefinite)
        .await;
    clock.advance(Duration::from_secs(100 * 365 * 86_400));
    assert!(cache.get("key").await.is_some());
}
