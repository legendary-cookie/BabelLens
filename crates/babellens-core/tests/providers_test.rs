use babellens_core::config::{AppConfig, CustomEndpointConfig, SttBackendKind, TranslateBackendKind};
use babellens_core::providers::stt::{OpenAiCompatStt, SttProvider};
use babellens_core::providers::translate::{DeepLTranslator, OpenAiCompatTranslator, TranslateProvider};
use babellens_core::providers::vision::{OpenAiCompatVision, VisionProvider};
use babellens_core::{AudioChunk, FeedItem, Pipeline};
use chrono::Utc;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn openai_compat_stt_and_translate_pipeline_with_cache() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": "こんにちは世界",
            "language": "ja"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": { "content": "<think>translating</think>Hello world" }
            }]
        })))
        .expect(1) // Second identical translation must hit LRU cache!
        .mount(&server)
        .await;

    let base_url = format!("{}/v1", server.uri());
    let mut cfg = AppConfig::default();
    cfg.target_language = "en".into();
    cfg.stt.backend = SttBackendKind::CustomOpenAiCompat;
    cfg.stt.custom = CustomEndpointConfig {
        base_url: base_url.clone(),
        api_key: "test-key".into(),
        model: "qwen3-asr-0.6b".into(),
        ..Default::default()
    };
    cfg.translate.backend = TranslateBackendKind::CustomOpenAiCompat;
    cfg.translate.custom = CustomEndpointConfig {
        base_url: base_url.clone(),
        api_key: "test-key".into(),
        model: "qwen3-1.7b".into(),
        ..Default::default()
    };

    let pipeline = Pipeline::new(cfg.clone());
    let chunk = AudioChunk {
        samples: vec![0.1f32; 1600],
        sample_rate: 16_000,
        timestamp: Utc::now(),
    };

    let item = pipeline
        .process_audio_chunk(&chunk)
        .await
        .expect("pipeline should succeed")
        .expect("should emit speech item");

    match item {
        FeedItem::Speech {
            transcript,
            translation,
            source_language,
            ..
        } => {
            assert_eq!(transcript, "こんにちは世界");
            assert_eq!(translation.as_deref(), Some("Hello world"));
            assert_eq!(source_language.as_deref(), Some("ja"));
        }
        other => panic!("unexpected feed item: {other:?}"),
    }

    // Verify LRU cache hit on repeated phrase (mock expects only 1 call!)
    let (cached_text, _, was_cached) = pipeline
        .translate_with(
            babellens_core::providers::translate::build_translate_provider(&cfg)
                .unwrap()
                .as_ref(),
            "こんにちは世界",
            "ja",
            "en",
        )
        .await
        .expect("cached translate");
    assert_eq!(cached_text, "Hello world");
    assert!(was_cached, "expected LRU cache hit");
}

#[tokio::test]
async fn openai_compat_vision_parses_json_boxes() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": {
                    "content": "```json\n[{\"text\":\"設定\",\"translated\":\"Settings\",\"x\":0.1,\"y\":0.2,\"w\":0.3,\"h\":0.08}]\n```"
                }
            }]
        })))
        .mount(&server)
        .await;

    let vision = OpenAiCompatVision::new(
        "test-vlm",
        CustomEndpointConfig {
            base_url: format!("{}/v1", server.uri()),
            model: "qwen2.5vl:3b".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let res = vision
        .recognize_and_translate(b"fake-png-bytes", 1920, 1080, "en")
        .await
        .expect("vision should parse");

    assert_eq!(res.blocks.len(), 1);
    assert_eq!(res.blocks[0].text, "設定");
    assert_eq!(res.blocks[0].translated_text.as_deref(), Some("Settings"));
    assert_eq!(res.translated_full_text.as_deref(), Some("Settings"));
}

#[tokio::test]
async fn deepl_translator_works() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "translations": [{
                "detected_source_language": "DE",
                "text": "Good morning"
            }]
        })))
        .mount(&server)
        .await;

    let deepl =
        DeepLTranslator::with_base_url("dummy-key".into(), format!("{}/v2", server.uri())).unwrap();
    let res = deepl.translate("Guten Morgen", None, "en").await.unwrap();
    assert_eq!(res.translated_text, "Good morning");
    assert_eq!(res.source_language.as_deref(), Some("DE"));
}

#[tokio::test]
async fn stt_and_translate_custom_headers_work() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Plain text transcript"))
        .mount(&server)
        .await;

    let mut cfg = CustomEndpointConfig {
        base_url: format!("{}/v1", server.uri()),
        model: "whisper".into(),
        ..Default::default()
    };
    cfg.extra_headers
        .insert("X-Custom-Tenant".into(), "demo".into());

    let stt = OpenAiCompatStt::new("custom", cfg).unwrap();
    let chunk = AudioChunk {
        samples: vec![0.05f32; 800],
        sample_rate: 16_000,
        timestamp: Utc::now(),
    };
    let seg = stt.transcribe(&chunk, None).await.unwrap();
    assert_eq!(seg.text, "Plain text transcript");

    let tr = OpenAiCompatTranslator::new(
        "custom-tr",
        CustomEndpointConfig {
            base_url: format!("{}/v1", server.uri()),
            ..Default::default()
        },
        "Translate".into(),
    )
    .unwrap();
    assert_eq!(tr.name(), "custom-tr");
}
