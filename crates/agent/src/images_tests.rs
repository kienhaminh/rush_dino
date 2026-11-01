use super::{ImageGenerator, ImageRequest};
use serde_json::json;
use tempfile::tempdir;

#[tokio::test]
async fn rejects_invalid_inputs() {
    let cases = [
        (
            None,
            json!({"prompt": "a cat", "name": "test_cat"}),
            "GEMINI_API_KEY missing",
        ),
        (
            Some("   "),
            json!({"prompt": "a cat", "name": "test_cat"}),
            "GEMINI_API_KEY missing",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "foo/bar"}),
            "invalid name",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "../etc/passwd"}),
            "invalid name",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "resolution": "8K"}),
            "invalid resolution",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "aspectRatio": "5:3"}),
            "invalid aspect_ratio",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "provider": "dalle"}),
            "invalid image provider",
        ),
    ];

    for (api_key, input, expected_error) in cases {
        let dir = tempdir().unwrap();
        let images = ImageGenerator::new(api_key.map(str::to_owned), dir.path().to_path_buf());
        let request: ImageRequest = serde_json::from_value(input).unwrap();
        let err = images.generate(request, None).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(expected_error),
            "expected {expected_error:?}, got: {msg}"
        );
    }
}
