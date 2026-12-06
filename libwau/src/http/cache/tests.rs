use crate::http::{CacheTtl, HttpResponse, cache::Cache};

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
    let cache = Cache::new(dir.path());
    assert!(cache.get("missing").await.is_none());
}

#[tokio::test]
async fn cache_put_then_get_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    let response = sample_response("hello");
    cache.put("key", &response, CacheTtl::Indefinite).await;

    let hit = cache.get("key").await.unwrap();
    assert_eq!(hit, response);
}

#[tokio::test]
async fn cache_never_does_not_store() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    cache
        .put("key", &sample_response("hello"), CacheTtl::Never)
        .await;
    assert!(cache.get("key").await.is_none());
}

#[tokio::test]
async fn cache_entry_expires_after_ttl() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    cache
        .put(
            "key",
            &sample_response("hello"),
            CacheTtl::For(std::time::Duration::from_millis(0)),
        )
        .await;
    // TTL of 0 means "expires now or in the past" — already stale on read.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    assert!(cache.get("key").await.is_none());
}
