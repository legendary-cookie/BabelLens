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
    let mut cfg = AppConfig {
        target_language: "en".into(),
        ..Default::default()
    };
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
            assert_eq!(source_language.as_deref(), Some("Japanese"));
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

#[tokio::test]
async fn ocr_blocks_are_batch_translated_in_one_request() {
    let server = MockServer::start().await;

    // Must be called ONLY ONCE for 6 OCR blocks (2 skipped numeric, 1 duplicate, 3 unique strings)
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": {
                    "content": "[\"Start Game\", \"Options\", \"Exit\"]"
                }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut cfg = AppConfig {
        target_language: "en".into(),
        ..Default::default()
    };
    cfg.translate.backend = TranslateBackendKind::CustomOpenAiCompat;
    cfg.translate.custom = CustomEndpointConfig {
        base_url: format!("{}/v1", server.uri()),
        model: "qwen3-1.7b".into(),
        ..Default::default()
    };

    let pipeline = Pipeline::new(cfg);
    let make_block = |text: &str| babellens_core::OcrTextBlock {
        text: text.to_string(),
        translated_text: None,
        bounds: babellens_core::NormalizedRect {
            x: 0.1,
            y: 0.1,
            width: 0.2,
            height: 0.05,
        },
        confidence: None,
    };

    let blocks = vec![
        make_block("ゲーム開始"),
        make_block("12:45"),       // numeric -> skipped
        make_block("オプション"),
        make_block("ゲーム開始"),  // duplicate -> deduplicated
        make_block("99%"),         // numeric -> skipped
        make_block("終了"),
    ];

    let item = pipeline
        .process_ocr_blocks(blocks, 1920, 1080, "windows-ocr", None, 18, 30, None)
        .await
        .expect("batch OCR should succeed")
        .expect("should emit vision item");

    match item {
        FeedItem::Vision { result, .. } => {
            assert_eq!(result.blocks[0].translated_text.as_deref(), Some("Start Game"));
            assert_eq!(result.blocks[1].translated_text.as_deref(), Some("12:45"));
            assert_eq!(result.blocks[2].translated_text.as_deref(), Some("Options"));
            assert_eq!(result.blocks[3].translated_text.as_deref(), Some("Start Game"));
            assert_eq!(result.blocks[5].translated_text.as_deref(), Some("Exit"));
            assert_eq!(result.latency.translated_count, 3);
            assert_eq!(result.latency.cache_hits, 2);
            assert_eq!(result.latency.capture_ms, 18);
            assert_eq!(result.latency.inference_ms, 30);
        }
        other => panic!("unexpected item: {other:?}"),
    }
}

#[tokio::test]
async fn conversation_mode_identifies_person1_and_person2() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": { "content": "こんにちは" }
            }]
        })))
        .mount(&server)
        .await;

    let mut cfg = AppConfig::default();
    cfg.translate.backend = TranslateBackendKind::CustomOpenAiCompat;
    cfg.translate.custom = CustomEndpointConfig {
        base_url: format!("{}/v1", server.uri()),
        model: "qwen3-1.7b".into(),
        ..Default::default()
    };
    cfg.conversation.person1_name = "Alice (You)".into();
    cfg.conversation.person1_language = "en".into();
    cfg.conversation.person2_name = "Kenji".into();
    cfg.conversation.person2_language = "ja".into();

    let pipeline = Pipeline::new(cfg);

    let p1 = pipeline
        .process_conversation_text(babellens_core::SpeakerRole::Person1, "Hello", None)
        .await
        .unwrap()
        .unwrap();

    match p1 {
        FeedItem::Speech {
            speaker,
            speaker_label,
            target_language,
            translation,
            ..
        } => {
            assert_eq!(speaker, babellens_core::SpeakerRole::Person1);
            assert_eq!(speaker_label, "Alice (You)");
            assert_eq!(target_language, "ja");
            assert_eq!(translation.as_deref(), Some("こんにちは"));
        }
        other => panic!("expected speech item, got {other:?}"),
    }
}

#[test]
fn all_pipeline_events_and_config_roundtrip_json_cleanly() {
    let cfg = AppConfig::default();
    let cfg_json = serde_json::to_string(&cfg).expect("AppConfig must serialize");
    let _cfg_back: AppConfig = serde_json::from_str(&cfg_json).expect("AppConfig must deserialize");

    let speech = FeedItem::Speech {
        id: uuid::Uuid::new_v4(),
        speaker: babellens_core::SpeakerRole::Person1,
        speaker_label: "Person 1".into(),
        transcript: "Hello".into(),
        translation: Some("こんにちは".into()),
        source_language: Some("en".into()),
        target_language: "ja".into(),
        stt_provider: "local:qwen3-asr-0.6b".into(),
        translate_provider: Some("local-gguf".into()),
        latency: babellens_core::LatencyMetrics::default(),
        timestamp: Utc::now(),
    };
    let events = vec![
        babellens_core::PipelineEvent::FeedItem { item: Box::new(speech) },
        babellens_core::PipelineEvent::AudioLevel {
            speaker: babellens_core::SpeakerRole::Person2,
            rms: 0.12,
        },
        babellens_core::PipelineEvent::OverlayUpdate {
            blocks: vec![],
            subtitle: Some("Test".into()),
            target_rect: None,
        },
        babellens_core::PipelineEvent::StatusChanged {
            audio_running: true,
            vision_running: false,
            conversation_running: true,
            message: "ok".into(),
        },
    ];

    for evt in events {
        let json = serde_json::to_string(&evt).expect("PipelineEvent must serialize");
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(parsed.get("type").is_some(), "missing type tag: {json}");
        let _back: babellens_core::PipelineEvent =
            serde_json::from_str(&json).expect("PipelineEvent must deserialize");
    }
}

#[test]
fn config_redaction_masks_and_preserves_api_keys() {
    let mut real = AppConfig::default();
    real.stt.openai.api_key = "sk-secret-stt".into();
    real.translate.deepl_api_key = "deepl-secret".into();
    real.vision.gemini_api_key = "gemini-secret".into();

    let masked = real.redacted_for_ui();
    assert_eq!(masked.stt.openai.api_key, babellens_core::config::REDACTED_SECRET_SENTINEL);
    assert_eq!(masked.translate.deepl_api_key, babellens_core::config::REDACTED_SECRET_SENTINEL);
    assert_eq!(masked.vision.gemini_api_key, babellens_core::config::REDACTED_SECRET_SENTINEL);
    assert!(masked.stt.groq.api_key.is_empty());

    // Simulate UI editing target_language + replacing one key while keeping others masked
    let mut incoming = masked;
    incoming.target_language = "zh".into();
    incoming.translate.deepl_api_key = "deepl-new-key".into();
    incoming.merge_redacted_secrets(&real);

    assert_eq!(incoming.stt.openai.api_key, "sk-secret-stt");
    assert_eq!(incoming.translate.deepl_api_key, "deepl-new-key");
    assert_eq!(incoming.vision.gemini_api_key, "gemini-secret");
}

#[tokio::test]
async fn auto_conversation_detects_person1_and_person2_from_language() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": "こんにちは、元気ですか？"
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": { "content": "Hello, how are you?" }
            }]
        })))
        .mount(&server)
        .await;

    let base_url = format!("{}/v1", server.uri());
    let mut cfg = AppConfig::default();
    cfg.conversation.person1_language = "en".into();
    cfg.conversation.person2_language = "ja".into();
    cfg.conversation.auto_detect_speaker = true;
    cfg.stt.backend = SttBackendKind::CustomOpenAiCompat;
    cfg.stt.custom = CustomEndpointConfig {
        base_url: base_url.clone(),
        model: "qwen3-asr-0.6b".into(),
        ..Default::default()
    };
    cfg.translate.backend = TranslateBackendKind::CustomOpenAiCompat;
    cfg.translate.custom = CustomEndpointConfig {
        base_url,
        model: "qwen3-1.7b".into(),
        ..Default::default()
    };

    let pipeline = Pipeline::new(cfg);
    let chunk = AudioChunk {
        samples: vec![0.1f32; 1600],
        sample_rate: 16_000,
        timestamp: Utc::now(),
    };

    let item = pipeline
        .process_auto_conversation_chunk(&chunk)
        .await
        .unwrap()
        .unwrap();

    match item {
        FeedItem::Speech {
            speaker,
            source_language,
            target_language,
            translation,
            ..
        } => {
            assert_eq!(speaker, babellens_core::SpeakerRole::Person2);
            assert_eq!(source_language.as_deref(), Some("Japanese"));
            assert_eq!(target_language, "en");
            assert_eq!(translation.as_deref(), Some("Hello, how are you?"));
        }
        other => panic!("unexpected item: {other:?}"),
    }
}

/// Regression (E2E 2026-12-15): Qwen3-0.6B returned the batch JSON array untouched, so Lens
/// showed untranslated text. Echoed lines must be retried one at a time.
#[tokio::test]
async fn batch_translate_retries_lines_the_model_echoed_back() {
    use wiremock::matchers::body_string_contains;

    let server = MockServer::start().await;
    let lines = vec![
        "欢迎来到北京".to_string(),
        "Bienvenue a Paris. La gare est a droite.".to_string(),
        "Привет, как дела?".to_string(),
    ];

    // Batch request: the model echoes the input array unchanged.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("JSON array"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": serde_json::to_string(&lines).unwrap() } }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Single-line requests: the model translates correctly.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": "<think></think>TRANSLATED" } }]
        })))
        .expect(3)
        .mount(&server)
        .await;

    let tr = OpenAiCompatTranslator::new(
        "local",
        CustomEndpointConfig {
            base_url: format!("{}/v1", server.uri()),
            model: "qwen3-0.6b-q4_k_m".into(),
            ..Default::default()
        },
        "Translate.".into(),
    )
    .unwrap();

    let out = tr.translate_batch(&lines, None, "en").await.unwrap();
    let texts: Vec<&str> = out.iter().map(|r| r.translated_text.as_str()).collect();
    assert_eq!(texts, ["TRANSLATED", "TRANSLATED", "TRANSLATED"]);
    for (r, src) in out.iter().zip(&lines) {
        assert_eq!(&r.source_text, src, "results must stay in input order");
    }
}

/// Lines a model legitimately leaves unchanged (UI words already in the target language)
/// must not trigger extra requests when the rest of the batch was translated.
#[tokio::test]
async fn batch_translate_keeps_legitimate_unchanged_lines() {
    let server = MockServer::start().await;
    let lines = vec![
        "File".to_string(),
        "欢迎来到北京".to_string(),
        "Bonjour tout le monde".to_string(),
    ];
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": "[\"File\", \"Welcome to Beijing\", \"Hello everyone\"]" } }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let tr = OpenAiCompatTranslator::new(
        "local",
        CustomEndpointConfig {
            base_url: format!("{}/v1", server.uri()),
            model: "qwen3-0.6b-q4_k_m".into(),
            ..Default::default()
        },
        "Translate.".into(),
    )
    .unwrap();

    let out = tr.translate_batch(&lines, None, "en").await.unwrap();
    let texts: Vec<&str> = out.iter().map(|r| r.translated_text.as_str()).collect();
    assert_eq!(texts, ["File", "Welcome to Beijing", "Hello everyone"]);
}

/// Live check against a running llama-server with the bundled Qwen3-0.6B model, using the
/// 23 lines OCR read from Notepad in the 2026-12-15 E2E test. Run manually:
/// `BABELLENS_LIVE_URL=http://127.0.0.1:18421/v1 cargo test -p babellens-core --test providers_test live_ -- --ignored --nocapture`
#[tokio::test]
#[ignore = "needs a running local llama-server"]
async fn live_batch_translate_of_e2e_ocr_lines_is_not_echoed() {
    let Ok(url) = std::env::var("BABELLENS_LIVE_URL") else {
        eprintln!("BABELLENS_LIVE_URL not set; skipping");
        return;
    };
    let lines: Vec<String> = [
        "Dispatcharr-", "Las", "infinidysk-ac curl -f:", "#Autc", "lwillw", "Kamer",
        "wg-SG-99.cc", "ocr-target.tx", "ocr-te", "File", "Edit", "View", "H1v",
        "欢迎来到北京。地铁站在左边", "Bienvenue a Paris. La gare est a droite.", "ПриBeT,",
        "Kak nena?", "営業時間10:00-20:00", "Plain text", "Ln 1, Col 1", "93 characters",
        "Windows (CRLF)", "UTF-8",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let tr = OpenAiCompatTranslator::new(
        "local",
        CustomEndpointConfig {
            base_url: url,
            model: "qwen3-0.6b-q4_k_m".into(),
            timeout_secs: 120,
            ..Default::default()
        },
        "You are a precise real-time translator. Translate the user's text into the requested target language naturally and concisely. Output ONLY the translation with no commentary or quotes.".into(),
    )
    .unwrap();
    for probe in ["Plain text", "欢迎来到北京。地铁站在左边"] {
        let t = std::time::Instant::now();
        let r = tr.translate(probe, None, "en").await.unwrap();
        eprintln!("single {probe:?} took {:?} -> {:?}", t.elapsed(), r.translated_text);
    }
    let t = std::time::Instant::now();
    let out = tr.translate_batch(&lines, None, "en").await.unwrap();
    eprintln!("batch of {} lines took {:?}", lines.len(), t.elapsed());
    for (src, r) in lines.iter().zip(&out) {
        eprintln!("{src:?} -> {:?}", r.translated_text);
    }
    for key in ["欢迎来到北京。地铁站在左边", "Bienvenue a Paris. La gare est a droite.", "営業時間10:00-20:00"] {
        let i = lines.iter().position(|l| l == key).unwrap();
        assert_ne!(out[i].translated_text.trim(), key, "still echoed: {key}");
    }
}
